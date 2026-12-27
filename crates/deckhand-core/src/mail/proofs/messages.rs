//! What two agents see, through their own commands and their own queues.

use super::*;
use crate::{
    engine::command::Answer,
    mail::{Mail, propose_send},
    model::place::Place,
};
use deckhand_protocol::{
    command::agents::{AgentSend, MailState, Wait},
    message::{EventsSubscribe, Finished},
    policy::Reach,
};

struct Peers {
    desk: Desk,
    links: Vec<Someone>,
}
impl Peers {
    fn new(n: u64) -> Self {
        let mut desk = Desk::of(setup(), &CAST);
        let mut links = vec![desk.window()];
        for i in 1..=n {
            has_an_agent(&mut desk, i);
            desk.may(i, Level::Free, Some(Reach::AllLocal));
            desk.does(|cx| activity::began(cx, agent(i), ChildKey::new(i).unwrap()));
            links.push(desk.program(token(i)));
        }
        Self { desk, links }
    }
    fn call(&mut self, n: usize, name: &str, args: Value) -> Result<Value, Refusal> {
        said(&mut self.desk, &mut self.links[n], command(name, args))
    }
    fn send(&mut self, from: usize, to: usize, ask: bool) -> Result<Value, Refusal> {
        self.call(from, "agent.send", json!({"to": format!("agt_{to}"), "text":"Note", "expects_reply":ask})).map(|it| it["mail"].clone())
    }
    fn inbox(&mut self, n: usize) -> Vec<Value> {
        self.call(n, "agent.inbox", json!({})).unwrap()["mail"].as_array().unwrap().clone()
    }
    fn mute(&mut self, n: usize, muted: bool) {
        self.call(0, "agent.mute", json!({"agent":format!("agt_{n}"), "muted":muted})).unwrap();
    }
    fn wait(&mut self, n: usize, mail: &Value, ms: u32) {
        self.desk.asks(&mut self.links[n], command("wait", json!({"any":[{"kind":"reply", "mail":mail}], "timeout_ms":ms})));
        assert_eq!(self.desk.answer(&mut self.links[n]), Heard::Pending);
    }
    fn propose(&mut self, args: Value) -> Result<Value, Refusal> {
        let send: AgentSend = serde_json::from_value(args).unwrap();
        let mut got = None;
        self.desk.does_as(&self.links[1], |cx| got = Some(propose_send(send, cx)));
        let Answer::Now(reply) = got.unwrap()? else { panic!("a proposal does not wait") };
        assert_eq!(reply.state, MailState::AwaitingApproval);
        Ok(json!(reply.mail))
    }
    fn news(&mut self, n: usize) -> Value {
        self.desk.later(Duration::ZERO);
        let given = self.desk.hears(&mut self.links[n]);
        let [CoreMessage::Finished(Finished { answer, .. })] = given.as_slice() else { panic!("{given:?}") };
        let reply = answer.clone().read::<Wait>().unwrap();
        assert_eq!(reply.news.len(), 1, "{reply:?}");
        serde_json::to_value(&reply.news[0]).unwrap()
    }
}

#[test]
fn read_is_not_answered_and_mute_does_not_stop_a_reply() {
    let mut p = Peers::new(3);
    let mail = p.send(1, 2, true).unwrap();
    assert_eq!(p.inbox(2)[0]["state"], "queued");
    let read = json!({"mail":mail});
    assert_eq!(code(p.call(3, "agent.inbox", read.clone())), ErrorCode::NotFound);
    assert!(p.call(2, "agent.inbox", read).unwrap()["mail"][0]["text"].as_str().unwrap().contains("Note"));
    assert_eq!(p.inbox(2)[0]["state"], "read");
    p.mute(1, true);
    assert_eq!(code(p.send(2, 1, false)), ErrorCode::Muted);
    p.wait(1, &mail, 10_000);
    let answer = json!({"mail":mail,"text":"My answer"});
    assert_eq!(code(p.call(3, "agent.reply", answer.clone())), ErrorCode::NotFound);
    p.call(2, "agent.reply", answer.clone()).unwrap();
    assert_eq!(code(p.call(2, "agent.reply", answer)), ErrorCode::AlreadyAnswered);
    assert!(p.news(1)["news"]["text"].as_str().unwrap().contains("My answer"));
    assert!(p.inbox(2).is_empty());
}

#[test]
fn only_circles_are_refused_including_read_questions() {
    let mut p = Peers::new(4);
    for (from, to) in [(1, 2), (1, 3), (2, 4), (3, 4)] {
        let mail = p.send(from, to, true).unwrap();
        p.call(to, "agent.inbox", json!({"mail":mail})).unwrap();
    }
    assert_eq!(code(p.send(4, 1, true)), ErrorCode::WaitCycle);
    p.send(4, 1, false).unwrap();
    p.desk.later(Duration::from_secs(120));
    p.send(4, 1, true).unwrap();
}

#[test]
fn approval_is_for_these_two_agents_here_and_now() {
    let mut p = Peers::new(2);
    let folder = |p: &mut Peers, path: &str| p.desk.does(|cx| activity::known(cx, agent(2), |it| it.folder = Some(Place::new(path).unwrap())));
    folder(&mut p, "/w/site");
    let mail = p.propose(json!({"to":"tab_2","text":"Hello", "folder":"/w/./docs/../site/", "expects_reply":true})).unwrap();
    let approve = |p: &mut Peers| p.call(0, "agent.mail_approve", json!({"mail":mail}));
    assert!(p.inbox(2).is_empty());
    assert_eq!(code(p.send(2, 1, true)), ErrorCode::WaitCycle);
    p.mute(2, true);
    assert_eq!(code(approve(&mut p)), ErrorCode::Muted);
    p.mute(2, false);
    p.desk.may(1, Level::Free, Some(Reach::OwnSession));
    assert_eq!(code(approve(&mut p)), ErrorCode::OutOfReach);
    p.desk.may(1, Level::Free, Some(Reach::AllLocal));
    folder(&mut p, "/w/elsewhere");
    assert_eq!(code(approve(&mut p)), ErrorCode::Stale);
    folder(&mut p, "/w/site");
    p.desk.does(|cx| activity::known(cx, agent(1), |it| it.tab = Some(tab(9))));
    assert_eq!(code(approve(&mut p)), ErrorCode::Gone);
    assert!(p.inbox(2).is_empty());
    p.desk.does(|cx| activity::known(cx, agent(1), |it| it.tab = Some(tab(1))));
    approve(&mut p).unwrap();
    assert_eq!(p.inbox(2)[0]["mail"], mail);
    assert_eq!(code(approve(&mut p)), ErrorCode::NotNow);
}

#[test]
pub(crate) fn a_question_has_one_end() {
    for (index, why) in ["expired", "declined", "gone", "cancelled"].into_iter().enumerate() {
        let mut p = Peers::new(2);
        let args = json!({"to":"agt_2","text":"Which?","expects_reply":true,"expires_ms":1});
        let mail = if index <= 1 { p.propose(args).unwrap() } else { p.call(1, "agent.send", args).unwrap()["mail"].clone() };
        p.wait(1, &mail, 5_000);
        p.desk.later(Duration::from_millis(4999));
        assert!(p.desk.hears(&mut p.links[1]).is_empty());
        match index {
            0 => p.desk.later(Duration::from_millis(1)),
            1 => {
                p.call(0, "agent.mail_drop", json!({"mail":mail})).unwrap();
            }
            2 => p.desk.does(|cx| activity::ended(cx, agent(2))),
            _ => {
                let mut other = p.desk.program(token(1));
                said(&mut p.desk, &mut other, command("agent.mail_cancel", json!({"mail":mail}))).unwrap();
            }
        }
        let news = p.news(1);
        assert_eq!(news["news"]["without"], why, "{news}");
        assert!(p.call(0, "agent.mail_approve", json!({"mail":mail})).is_err());
        assert!(p.call(2, "agent.reply", json!({"mail":mail,"text":"late"})).is_err());
        p.desk.says(&p.links[1], &ClientMessage::NewsSeen(NewsSeen { seq: serde_json::from_value(news["seq"].clone()).unwrap() }));
        p.desk.later(Duration::from_secs(600));
        assert!(p.call(1, "wait", json!({})).unwrap()["news"].as_array().unwrap().is_empty());
    }
    let mut p = Peers::new(2);
    let now = p.desk.there.0.borrow().now;
    let sent = p.call(1, "agent.send", json!({"to":"agt_2","text":"Which?","expects_reply":true,"expires_ms":700000})).unwrap();
    assert_eq!(sent["expires"], now + 600_000);
}

#[test]
pub(crate) fn a_body_is_private_and_cannot_end_its_fence() {
    let mut p = Peers::new(3);
    let mut listener = p.desk.program(crate::engine::testing::for_script());
    p.desk.says(&listener, &ClientMessage::EventsSubscribe(EventsSubscribe { only: None, project: None, session: None, harness: None, since: None }));
    p.desk.watch(&mut p.links[0], &[ViewName::Tabs, ViewName::Attention, ViewName::Agents]);
    let canary = "apricotCanary";
    let body = format!("{canary}\t\n```\u{202e}```\u{2028}\u{1b}\nNext");
    let proposal = p.propose(json!({"to":"agt_2","text":body})).unwrap();
    let mail = p.call(1, "agent.send", json!({"to":"agt_2","text":body,"expects_reply":true})).unwrap()["mail"].clone();
    let headers = p.inbox(2);
    assert_eq!(headers.len(), 1);
    let refused = p.call(3, "agent.reply", json!({"mail":mail,"text":body})).unwrap_err();
    p.desk.hears(&mut p.links[0]);
    let views = serde_json::to_string(p.links[0].views.views()).unwrap();
    assert_eq!(p.links[0].views.views().attention.as_ref().unwrap().mail, 1);
    assert!(views.contains(proposal.as_str().unwrap()));
    let events = p.desk.hears(&mut listener);
    let log = p.desk.there.0.borrow().happened.join("\n");
    assert!(views.contains("waiting_mail") && events.iter().any(|e| matches!(e, CoreMessage::Event(_))) && log.contains("agent.send"), "{views} {events:?} {log}");
    for out in [format!("{views:?}"), format!("{events:?}"), log, format!("{refused:?}"), format!("{headers:?}")] {
        assert!(!out.contains(canary), "{out}");
    }
    let read = p.call(2, "agent.inbox", json!({"mail":mail})).unwrap();
    let text = read["mail"][0]["text"].as_str().unwrap();
    assert!(text.contains(&format!("\n```````\n{canary}\t\n``````\nNext\n```````")), "{text:?}");
    for (text, why) in [("\u{202e}\u{2028}".into(), ErrorCode::BadArguments), (format!("{}\u{202e}", "x".repeat(16384)), ErrorCode::TooLarge)] {
        assert_eq!(code(p.call(1, "agent.send", json!({"to":"agt_2","text":text}))), why);
        assert_eq!(code(p.call(2, "agent.reply", json!({"mail":mail,"text":text}))), why);
    }
    p.call(2, "agent.reply", json!({"mail":mail,"text":body})).unwrap();
    assert_eq!(p.call(1, "agent.inbox", json!({"mail":mail})).unwrap()["mail"][0]["text"], text);
    assert!(!format!("{:?}", p.desk.hears(&mut listener)).contains(canary));
    assert!(!p.desk.there.0.borrow().happened.join("\n").contains(canary));
}

#[test]
pub(crate) fn room_is_not_made_by_forgetting_a_question() {
    let mut p = Peers::new(6);
    let first = p.send(1, 2, true).unwrap();
    for _ in 1..16 {
        p.send(1, 2, true).unwrap();
    }
    let full = p.send(1, 2, false).unwrap_err();
    assert_eq!(full.code(), ErrorCode::QueueFull);
    assert!(full.message().contains("16") && full.message().contains(first.as_str().unwrap()));
    p.call(2, "agent.inbox", json!({"mail":first})).unwrap();
    for n in 3..=5 {
        for _ in 0..16 {
            p.send(1, n, true).unwrap();
        }
    }
    assert_eq!(code(p.send(1, 6, true)), ErrorCode::QueueFull);
    let mut oldest = None;
    p.desk.does_as(&p.links[1], |cx| {
        use crate::engine::Handle;
        for _ in 0..257 {
            let send: AgentSend = serde_json::from_value(json!({"to":"agt_6","text":"hello"})).unwrap();
            let Answer::Now(it) = send.run(cx).unwrap() else { unreachable!() };
            oldest.get_or_insert(it.mail);
            let cancel = deckhand_protocol::command::agents::AgentMailCancel { mail: it.mail };
            let _ = cancel.run(cx).unwrap();
        }
    });
    assert!(p.desk.model()[Mail].messages.get(&oldest.unwrap()).is_none());
    assert_eq!(p.desk.model()[Mail].messages.len(), 256 + 64);
    p.call(2, "agent.reply", json!({"mail":first,"text":"Still here"})).unwrap();
    p.send(1, 6, true).unwrap();
}

#[test]
pub(crate) fn a_burst_then_one_more() {
    for (level, burst, ms) in [(Level::Strict, 20, 1000), (Level::Balanced, 30, 1000), (Level::Free, 500, 20)] {
        let mut p = Peers::new(2);
        p.desk.may(1, level, Some(Reach::AllLocal));
        let first = p.propose(json!({"to":"agt_2","text":"hi"})).unwrap();
        p.desk.does_as(&p.links[1], |cx| {
            use crate::engine::Handle;
            for _ in 1..burst {
                let send: AgentSend = serde_json::from_value(json!({"to":"agt_2","text":"hello"})).unwrap();
                let Answer::Now(it) = propose_send(send, cx).unwrap() else { unreachable!() };
                let _ = deckhand_protocol::command::agents::AgentMailCancel { mail: it.mail }.run(cx).unwrap();
            }
        });
        // Approving a previously proposed message does NOT re-charge the sender's rate bucket.
        p.call(0, "agent.mail_approve", json!({"mail":first})).unwrap();
        // The (burst + 1)-th send IS rate-limited until the bucket refills.
        assert_eq!(code(p.propose(json!({"to":"agt_2","text":"one too many"}))), ErrorCode::RateLimited);
        p.desk.later(Duration::from_millis(ms));
        p.propose(json!({"to":"agt_2","text":"after refill"})).unwrap();
    }
}

#[test]
fn quiet_until_woken_and_one_number_across_a_restart() {
    let mut p = Peers::new(2);
    p.links[2] = integration(&mut p.desk, 2, &ABILITIES);
    let report = json!({"facts":[{"fact":"now","turn":false,"running":[],"dialogs":[]}]});
    p.call(2, "agent.report", report.clone()).unwrap();
    let heard = |p: &mut Peers| {
        p.desk.later(Duration::ZERO);
        p.desk.hears(&mut p.links[2]).into_iter().filter_map(|it| if let CoreMessage::News(it) = it { Some(it.news) } else { None }).flatten().map(|news| json!(news)).collect::<Vec<_>>()
    };
    let quiet = p.send(1, 2, false).unwrap();
    assert!(heard(&mut p).is_empty());
    // A quiet FYI never wakes an idle target on its own, so `agent.watch` for `finished` must not hang waiting on it.
    let watch_quiet = p.call(1, "agent.watch", json!({"agent":"agt_2","on":["finished"]})).unwrap();
    assert_ne!(watch_quiet["already"], Value::Null, "quiet mail must not block Finished watch");
    // A waking message waiting for approval DOES hold `finished` until delivered.
    let pending_wake = p.propose(json!({"to":"agt_2","text":"please wake","wake":true})).unwrap();
    let watch_wake = p.call(1, "agent.watch", json!({"agent":"agt_2","on":["finished"]})).unwrap();
    assert_eq!(watch_wake["already"], Value::Null, "waking mail must hold Finished watch");
    p.call(0, "agent.mail_drop", json!({"mail":pending_wake})).unwrap();
    let question = p.send(1, 2, true).unwrap();
    let batch = heard(&mut p);
    assert_eq!(batch.len(), 2);
    assert_eq!(batch[0]["news"]["mail"], quiet);
    assert_eq!(batch[0]["quiet"], true);
    assert_eq!(batch[1]["news"]["mail"], question);
    assert_ne!(batch[1]["quiet"], true);
    p.desk.restart(Ends::Killed);
    p.desk.comes_back(&mut p.links[1]);
    p.links[2] = integration(&mut p.desk, 2, &ABILITIES);
    p.call(2, "agent.report", report).unwrap();
    assert_eq!(heard(&mut p), batch, "a lost receipt repeats only the same numbers");
    let seen = ClientMessage::NewsSeen(NewsSeen { seq: serde_json::from_value(batch[1]["seq"].clone()).unwrap() });
    for _ in 0..2 {
        p.desk.says(&p.links[2], &seen);
    }
    let inbox = p.inbox(2);
    assert_eq!(inbox.len(), 1);
    assert_eq!(inbox[0]["state"], "read");
    assert!(heard(&mut p).is_empty());
    p.call(1, "agent.send", json!({"to":"agt_2","text":"wake up","wake":true})).unwrap();
    assert_eq!(heard(&mut p).len(), 1);
}

#[test]
fn unsent_words_do_not_escape_through_a_hook() {
    let mut p = Peers::new(2);
    let hook = |p: &mut Peers| p.call(2, "agent.report", json!({"takes_news":true,"facts":[{"fact":"now","turn":false,"running":[],"dialogs":[]}]})).unwrap()["news"].clone();
    let read = p.send(1, 2, false).unwrap();
    let drop = p.send(1, 2, true).unwrap();
    let keep = p.send(1, 2, false).unwrap();
    p.mute(2, true);
    assert_eq!(hook(&mut p), Value::Null);
    p.call(0, "agent.mail_drop", json!({"mail":drop})).unwrap();
    p.mute(2, false);
    p.call(2, "agent.inbox", json!({"mail":read})).unwrap();
    let shown = hook(&mut p);
    assert_eq!(shown.as_array().unwrap().len(), 1);
    assert_eq!(shown[0]["news"]["mail"], keep);
    let unsent = p.send(1, 2, false).unwrap();
    p.desk.does(|cx| activity::ended(cx, agent(1)));
    assert_eq!(p.inbox(2)[0]["mail"], keep);
    assert_eq!(code(p.call(2, "agent.inbox", json!({"mail":unsent}))), ErrorCode::NotFound);
    // `keep` is still unacked in flight (re-offered without `unsent`); dropping `keep` clears both inbox and hook.
    let again = hook(&mut p);
    assert_eq!(again.as_array().unwrap().len(), 1);
    assert_eq!(again[0]["news"]["mail"], keep);
    p.call(0, "agent.mail_drop", json!({"mail":keep})).unwrap();
    assert!(p.inbox(2).is_empty());
    assert_eq!(hook(&mut p), Value::Null);
}

#[test]
fn both_conversations_bind_once_and_answers_survive_the_readers_exit() {
    let mut p = Peers::new(2);
    let report = |p: &mut Peers, n: usize, conv: &str| {
        p.desk.later(Duration::from_millis(1));
        p.call(n, "agent.report", json!({"facts":[{"fact":"now","turn":true,"running":[],"dialogs":[]}],"conversation":{"conversation":conv,"resumed":false}})).unwrap();
    };
    let queued = p.send(1, 2, false).unwrap();
    let first = p.propose(json!({"to":"tab_2","text":"question", "expects_reply":true})).unwrap();
    report(&mut p, 1, "conv_first");
    report(&mut p, 2, "conv_second");
    let given = p.call(2, "wait", json!({})).unwrap()["news"][0].clone();
    assert_eq!(given["news"]["mail"], queued);
    assert_eq!(given["news"]["from"]["conversation"], "conv_first");
    p.call(2, "agent.inbox", json!({"mail":queued})).unwrap();
    p.call(0, "agent.mail_approve", json!({"mail":first})).unwrap();
    let from = p.inbox(2)[0]["from"].clone();
    assert_eq!(from["conversation"], "conv_first");
    assert_eq!(from["tab"], "tab_1");
    let later = p.propose(json!({"to":"tab_2","text":"another"})).unwrap();
    report(&mut p, 2, "conv_other");
    assert!(p.inbox(2).is_empty());
    assert!(p.call(0, "agent.mail_approve", json!({"mail":later})).is_err());
    let gone = p.call(1, "wait", json!({})).unwrap()["news"][0].clone();
    assert_eq!(gone["news"]["without"], "gone");
    let second = p.send(1, 2, true).unwrap();
    p.call(2, "agent.reply", json!({"mail":second,"text":"here"})).unwrap();
    p.desk.does(|cx| activity::ended(cx, agent(2)));
    let reply = p.call(1, "wait", json!({"seen":gone["seq"]})).unwrap()["news"][0].clone();
    assert_eq!(reply["news"]["mail"], second);
    report(&mut p, 1, "conv_other_sender");
    assert_eq!(code(p.call(1, "agent.inbox", json!({"mail":second}))), ErrorCode::NotFound);
}

#[test]
fn a_wait_that_went_does_not_take_its_question_with_it() {
    let mut p = Peers::new(2);
    let mail = p.send(1, 2, true).unwrap();
    let request = p.desk.asks(&mut p.links[1], command("wait", json!({})));
    assert_eq!(p.desk.answer(&mut p.links[1]), Heard::Pending);
    let mut other = p.desk.program(token(1));
    said(&mut p.desk, &mut other, command("request.cancel", json!({"request":request}))).unwrap();
    assert_eq!(p.desk.answer(&mut p.links[1]), Heard::Finished(Box::new(Heard::Refused(ErrorCode::Cancelled))));
    p.wait(1, &mail, 10);
    p.desk.later(Duration::from_millis(10));
    let given = p.desk.hears(&mut p.links[1]);
    let [CoreMessage::Finished(Finished { answer, .. })] = given.as_slice() else { panic!("once") };
    assert_eq!(answer.clone().read::<Wait>().unwrap().timed_out, Some(true));
    p.wait(1, &mail, 5000);
    p.desk.hangs_up(&p.links[1]);
    p.call(2, "agent.reply", json!({"mail":mail,"text":"here"})).unwrap();
    let reply = said(&mut p.desk, &mut other, command("wait", json!({}))).unwrap();
    assert_eq!(reply["news"][0]["news"]["mail"], mail);
}

#[test]
fn a_terminal_gets_one_fixed_line_behind_held_prompts() {
    use crate::{harness, launch, probe::Probe, workspace};
    use deckhand_protocol::{activity::Seen, command::agents::AgentStart, text::Text};
    let mut desk = Desk::new();
    desk.attaches();
    let program = "/home/ada/bin/scripted";
    desk.there.0.borrow().files.put(program, "");
    desk.there.0.borrow().files.mode(program, 0o755);
    desk.does(|cx| {
        cx.model[Probe].set("keeps", "1");
        let env = [("HOME", "/home/ada"), ("PATH", "/home/ada/bin:/usr/bin")];
        launch::users_environment(cx, env.map(|(k, v)| (k.into(), v.into())).into());
        workspace::holds(cx, [(workspace::Held::Chats, Place::new("/home/ada/chats").unwrap())]);
    });
    let mut window = looks(&mut desk);
    desk.asks(&mut window, command("agent.start", json!({"harness":"scripted","place":{"kind":"session"}})));
    assert_eq!(desk.answer(&mut window), Heard::Pending);
    while desk.is_at_work("Looks { folders") {
        desk.works("Looks { folders");
    }
    desk.works("Looks { harness");
    desk.holder(|h| h.reads_all());
    let child = desk.there.0.borrow().holder.starting()[0];
    desk.holder(|h| vec![h.starts(child)]);
    let Some(CoreMessage::Finished(end)) = desk.hears(&mut window).pop() else { panic!("not started") };
    let started = end.answer.read::<AgentStart>().unwrap();
    let to = started.agent;
    desk.does(|cx| {
        let facts = serde_json::from_value(json!([{"fact":"turn_ended","how":"finished"}])).unwrap();
        activity::saw(cx, to, child, Seen { began: None, conversation: None, facts }).unwrap();
        harness::give(cx, to, harness::Give { what: harness::What::Prompt(Text::new("Before").unwrap()), within: None }).unwrap();
    });
    desk.may(99, Level::Free, Some(Reach::AllLocal));
    desk.does(|cx| {
        activity::comes(cx, agent(99), activity::testing::new(99));
        activity::began(cx, agent(99), ChildKey::new(99).unwrap());
    });
    let mut writer = desk.program(token(99));
    let mut sent_ids = Vec::new();
    for _ in 0..2 {
        let reply = said(&mut desk, &mut writer, command("agent.send", json!({"to":to,"text":"Never type this", "wake":true}))).unwrap();
        sent_ids.push(reply["mail"].clone());
        desk.later(Duration::ZERO);
    }
    desk.hears(&mut window);
    let TabShows::Agent(row) = &window.views.views().tabs.as_ref().unwrap().0[&started.tab.unwrap()].shows else { panic!() };
    let held = row.held.as_ref().unwrap();
    assert_eq!(held.len(), 2, "{row:?}");
    assert_eq!(held[0].text.as_str(), "Before");
    let line = held[1].text.as_str();
    assert!(line.is_ascii() && line.contains(sent_ids[0].as_str().unwrap()) && !line.contains("Never type"));
    // Cancelling the first waking message takes back its terminal notice and immediately re-issues one for the second waiting mail.
    said(&mut desk, &mut writer, command("agent.mail_cancel", json!({"mail":sent_ids[0]}))).unwrap();
    desk.hears(&mut window);
    let TabShows::Agent(row) = &window.views.views().tabs.as_ref().unwrap().0[&started.tab.unwrap()].shows else { panic!() };
    let held = row.held.as_ref().unwrap();
    assert_eq!(held.len(), 2, "second waiting mail must acquire a replacement terminal notice");
    assert!(held[1].text.as_str().contains(sent_ids[1].as_str().unwrap()), "replacement notice must name second mail: {}", held[1].text.as_str());
    let drop = command("agent.held", json!({"agent":to,"action":"drop_all","revision":row.held_revision}));
    said(&mut desk, &mut window, drop.clone()).unwrap();
    assert_eq!(code(said(&mut desk, &mut window, drop)), ErrorCode::Stale);
    said(&mut desk, &mut writer, command("agent.send", json!({"to":to,"text":"Another", "wake":true}))).unwrap();
    desk.later(Duration::ZERO);
    desk.hears(&mut window);
    let TabShows::Agent(row) = &window.views.views().tabs.as_ref().unwrap().0[&started.tab.unwrap()].shows else { panic!() };
    assert_eq!(row.held.as_ref().map(Vec::len), Some(1), "a dropped line does not silence later mail");
}

#[test]
fn refusal_on_disk_or_a_changed_account_leaves_nothing() {
    let mut p = Peers::new(2);
    p.desk.does(|cx| {
        let atlas = activity::New { role: deckhand_protocol::caller::AgentRole::Atlas, ..activity::testing::new(9) };
        activity::comes(cx, agent(9), atlas);
        activity::began(cx, agent(9), ChildKey::new(9).unwrap());
    });
    let to_atlas = json!({"to":"atlas","text":"Hello"});
    p.desk.may(1, Level::Strict, Some(Reach::AllLocal));
    assert_eq!(code(p.call(1, "agent.send", to_atlas.clone())), ErrorCode::NotPermitted);
    p.desk.may(1, Level::Free, Some(Reach::AllLocal));
    p.call(1, "agent.send", to_atlas).unwrap();
    p.desk.there.0.borrow_mut().trouble = Some(Refusal::new(ErrorCode::DiskFull, "full"));
    assert_eq!(code(p.send(1, 2, true)), ErrorCode::DiskFull);
    p.desk.there.0.borrow_mut().trouble = None;
    assert!(p.inbox(2).is_empty());
    let mail = p.propose(json!({"to":"agt_2","text":"hi"})).unwrap();
    p.desk.does(|cx| activity::known(cx, agent(2), |it| it.account = Some(activity::Account { name: "other".parse().unwrap(), folder: Place::new("/elsewhere").unwrap() })));
    assert_eq!(code(p.send(1, 2, true)), ErrorCode::NotFound);
    assert_eq!(code(p.call(0, "agent.mail_approve", json!({"mail":mail}))), ErrorCode::NotFound);
    assert_eq!(p.call(2, "wait", json!({})).unwrap()["news"], json!([]));
}

// The first event to settle a question wins; restarts and lost links change neither the winner nor its delivery number.
proptest::proptest! {
    #![proptest_config(proptest::test_runner::Config { cases: proptest::test_runner::Config::default().cases / 32, ..Default::default() })]
    #[test]
    fn the_first_end_wins(steps in proptest::collection::vec(0..8u8, 1..12)) { check_ends(steps); }
}
fn check_ends(steps: Vec<u8>) {
    let mut p = Peers::new(2);
    let mail = p.send(1, 2, true).unwrap();
    let mut answer = None;
    for step in steps.into_iter().chain([3]) {
        let it = json!({"mail":mail});
        let why = match step {
            0 => {
                assert_eq!(p.call(2, "agent.reply", json!({"mail":mail,"text":"yes"})).is_ok(), answer.is_none());
                "answered"
            }
            1 => {
                assert_eq!(p.call(1, "agent.mail_cancel", it).is_ok(), answer.is_none());
                "cancelled"
            }
            2 => {
                assert_eq!(p.call(0, "agent.mail_drop", it).is_ok(), answer.is_none());
                "declined"
            }
            3 => {
                p.desk.later(Duration::from_secs(120));
                "expired"
            }
            4 => {
                p.desk.restart(Ends::Killed);
                for who in &mut p.links {
                    p.desk.comes_back(who);
                }
                continue;
            }
            5 => {
                p.desk.leaves(&p.links[1]);
                p.desk.comes_back(&mut p.links[1]);
                continue;
            }
            6 => {
                p.mute(1, true);
                continue;
            }
            _ => {
                p.desk.does(|cx| activity::ended(cx, agent(2)));
                "gone"
            }
        };
        answer.get_or_insert(why);
    }
    let news = p.call(1, "wait", json!({})).unwrap()["news"].clone();
    assert_eq!(news.as_array().unwrap().len(), 1);
    let reply = &news[0]["news"];
    assert_eq!(reply["mail"], mail);
    assert_eq!(reply["without"].as_str().unwrap_or("answered"), answer.unwrap());
    p.desk.restart(Ends::Killed);
    p.desk.comes_back(&mut p.links[1]);
    assert_eq!(p.call(1, "wait", json!({})).unwrap()["news"], news);
    assert_eq!(p.call(1, "wait", json!({"seen":news[0]["seq"]})).unwrap()["news"], json!([]));
}

#[test]
fn a_receipt_for_a_pointer_is_not_a_read() {
    let mut p = Peers::new(2);
    let long = "`".repeat(16 * 1024);
    let images = json!([{"mime":"image/png","data":"aGk="}]);
    let sent = p.call(1, "agent.send", json!({"to":"agt_2","text":long,"images":images,"expects_reply":true})).unwrap();
    let it = p.call(2, "wait", json!({})).unwrap()["news"][0].clone();
    assert!(it["news"]["text"].as_str().unwrap().contains("agent.inbox"));
    assert_eq!(it["news"]["images"], 1);
    p.desk.says(&p.links[2], &ClientMessage::NewsSeen(NewsSeen { seq: serde_json::from_value(it["seq"].clone()).unwrap() }));
    assert_eq!(p.inbox(2)[0]["state"], "delivered");
    let mail = sent["mail"].clone();
    let read = p.call(2, "agent.inbox", json!({"mail":mail})).unwrap()["mail"][0].clone();
    assert_eq!(read["images"], images);
    assert!(read["text"].as_str().unwrap().contains(&format!("\n{long}\n")));
    p.call(2, "agent.reply", json!({"mail":mail,"text":long})).unwrap();
    assert_eq!(p.call(1, "agent.inbox", json!({"mail":mail})).unwrap()["mail"][0]["text"], read["text"]);
}

#[test]
fn in_flight_fyi_still_acks_to_read_after_sender_exit_or_mute() {
    // 1. Sender exits after reader took an FYI (`Is::Given`) but before NewsSeen: NewsSeen still marks it Read and frees the unread slot.
    let mut p = Peers::new(2);
    let m1 = p.send(1, 2, false).unwrap();
    let given = p.call(2, "wait", json!({})).unwrap()["news"][0].clone();
    assert_eq!(given["news"]["mail"], m1);
    p.desk.does(|cx| activity::ended(cx, agent(1)));
    p.desk.says(&p.links[2], &ClientMessage::NewsSeen(NewsSeen { seq: serde_json::from_value(given["seq"].clone()).unwrap() }));
    assert!(p.inbox(2).is_empty(), "in-flight FYI must transition to Read on NewsSeen after sender exit");

    // 2. Reader is muted after taking an FYI (`Is::Given`) but before NewsSeen: NewsSeen still marks it Read and frees the unread slot.
    let mut p2 = Peers::new(2);
    let m2 = p2.send(1, 2, false).unwrap();
    let given2 = p2.call(2, "wait", json!({})).unwrap()["news"][0].clone();
    assert_eq!(given2["news"]["mail"], m2);
    p2.mute(2, true);
    p2.desk.says(&p2.links[2], &ClientMessage::NewsSeen(NewsSeen { seq: serde_json::from_value(given2["seq"].clone()).unwrap() }));
    assert!(p2.inbox(2).is_empty(), "in-flight FYI must transition to Read on NewsSeen after mute");
}

#[test]
fn sender_exit_revokes_unread_reply_news_before_resume() {
    let mut p = Peers::new(2);
    let long = "x".repeat(8 * 1024);
    let mail = p.send(1, 2, true).unwrap();
    p.call(2, "agent.reply", json!({"mail":mail,"text":long})).unwrap();
    // Sender exits before consuming ReplyNews; ReplyNews must be revoked so a resumed run never receives a stale pointer.
    p.desk.does(|cx| activity::ended(cx, agent(1)));
    let mail_id: deckhand_protocol::id::MailId = serde_json::from_value(mail).unwrap();
    assert!(!activity::is_held(p.desk.model(), agent(1), crate::mail::message::is_reply(mail_id)), "stale ReplyNews must be revoked when sender exits");
}
