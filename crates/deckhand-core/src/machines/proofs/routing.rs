//! Requests here, actual machine messages in between, and the public answers and views on both sides.
use super::{
    TwoCores, line,
    r3::{jobs_view_with_last, rev, session_views},
};
use crate::{
    engine::{
        io::Event,
        testing::{Ends, Heard},
    },
    machines::{LinkEffect, on_core_message, take_pending_effects},
    policy,
};
use deckhand_protocol::{
    authority::{AcceptToken, Asker, Is, Target},
    command::{
        Command, CommandName,
        desk::{ConfirmAccept, ConfirmCancel, FolderProject, NewProject, ProjectAdd, ProjectSelect, SessionFocus, SessionMarkAllRead, SessionMarkUnread, SessionShowNone},
    },
    id::{AgentId, AskId, ConversationId, NoticeId, SessionId, TabId},
    message::{ClientMessage, CoreMessage, NeedsConfirmation, ResultMessage, Said, write},
    policy::{Level, Reach},
    text::{Secret, Text},
    view::{Asked, ViewFull, ViewName, Views},
};
fn connected() -> TwoCores {
    let mut c = TwoCores::new();
    c.pair_both_and_reach();
    c.connect_a_to_b();
    c
}
fn take(c: &mut TwoCores) -> Vec<ClientMessage> {
    c.a.tries(|cx| Ok(take_pending_effects(cx, c.id_b)))
        .unwrap()
        .into_iter()
        .flat_map(|e| match e {
            LinkEffect::Send { conn_gen, messages, .. } => {
                assert_eq!(Some(conn_gen), c.a_to_b_gen);
                messages
            }
            _ => vec![],
        })
        .collect()
}
fn show(c: &mut TwoCores, n: u64, views: Views) {
    let full = CoreMessage::ViewFull(ViewFull { at: rev(c.b.model().engine.run().get(), n + 100), views });
    let len = write(&full).len();
    let effects = c.a.tries(|cx| on_core_message(cx, c.id_b, c.a_to_b_gen.unwrap(), full, len).map_err(|why| why.0)).unwrap();
    assert!(effects.mirror_updated, "picture {n} on {:?}: {effects:?}", c.a_to_b_gen);
    c.a.hears(&mut c.win_a);
}
#[test]
fn browser_adds_folder_there_and_selects_only_its_own_view() {
    let mut c = connected();
    let mut page = c.a.browser();
    c.a.watch(&mut page, &[ViewName::Projects, ViewName::Desk]);
    let folder = "/work/project";
    c.b.there.0.borrow().files.folder(folder);
    c.a.asks(&mut page, ProjectAdd { what: NewProject::Folder(FolderProject { machine: Some(c.id_b), folder: deckhand_protocol::text::FileArg::new(folder).unwrap() }) });
    assert_eq!(c.a.answer(&mut page), Heard::Pending);
    let msgs = take(&mut c);
    assert_eq!(msgs.len(), 1);
    c.b.turn(Event::Said { link: c.b_link_for_a.unwrap(), bytes: write(&msgs[0]) });
    while c.b.is_at_work("Looks {") {
        c.b.works("Looks {");
    }
    c.pump_b_to_a();
    assert_eq!(c.a.answer(&mut page), Heard::Finished(Box::new(Heard::Done)));
    let id = *page.views.views().projects.as_ref().unwrap().0.keys().find(|id| id.machine == Some(c.id_b)).unwrap();
    c.a.asks(&mut page, ProjectSelect { project: id });
    assert_eq!(c.a.answer(&mut page), Heard::Done);
    assert_eq!(page.views.views().desk.as_ref().unwrap().project, Some(id));
    assert!(!c.a.there.0.borrow().store.keys().any(|(table, _)| table == "projects"));
    assert!(take(&mut c).is_empty());
}
fn picture(n: u64) -> Views {
    let mut v = session_views(None, n, "Remote");
    let row = v.sessions.as_mut().unwrap().0.values_mut().next().unwrap();
    row.main = Some(TabId::here(1));
    row.tabs.push(TabId::here(1));
    row.conversation = Some(ConversationId::named("same").unwrap());
    v
}
#[test]
fn selection_returns_by_conversation_unless_the_user_chose_even_empty() {
    let mut c = connected();
    show(&mut c, 2, picture(1));
    c.a.asks(&mut c.win_a, SessionFocus { session: SessionId::on(c.id_b, 1) });
    assert_eq!(c.a.answer(&mut c.win_a), Heard::Done);
    for choose_empty in [false, true] {
        c.cut_a_to_b();
        c.a.restart(Ends::Killed);
        c.win_a = c.a.window();
        c.a.watch(&mut c.win_a, &[ViewName::Desk, ViewName::Sessions]);
        assert!(c.win_a.views.views().sessions.as_ref().unwrap().0.is_empty());
        if choose_empty {
            c.a.asks(&mut c.win_a, SessionShowNone {});
            assert_eq!(c.a.answer(&mut c.win_a), Heard::Done);
        }
        c.connect_a_to_b();
        show(&mut c, 2, picture(2));
        assert_eq!(c.win_a.views.views().desk.as_ref().unwrap().session, (!choose_empty).then_some(SessionId::on(c.id_b, 2)));
        show(&mut c, 3, session_views(None, 3, "Files"));
        assert!(c.win_a.views.views().sessions.as_ref().unwrap().0.is_empty());
    }
}

#[test]
fn only_the_window_fans_out_and_a_dropped_peer_is_named_once() {
    let mut c = connected();
    let mut page = c.a.browser();
    c.a.asks(&mut page, SessionMarkAllRead {});
    assert_eq!(c.a.reply::<SessionMarkAllRead>(&mut page).count.get(), 0);
    assert!(take(&mut c).is_empty());
    for cut in [false, true] {
        c.a.asks(&mut c.win_a, SessionMarkAllRead {});
        assert_eq!(c.a.answer(&mut c.win_a), Heard::Pending);
        let messages = take(&mut c);
        assert_eq!(messages.len(), 1);
        if cut {
            c.cut_a_to_b();
        } else {
            c.b.turn(Event::Said { link: c.b_link_for_a.unwrap(), bytes: write(&messages[0]) });
            c.pump_b_to_a();
            assert!(c.b.tries(|cx| Ok(take_pending_effects(cx, c.id_a))).unwrap().is_empty());
        }
        let [CoreMessage::Finished(done)] = &c.a.hears(&mut c.win_a)[..] else { panic!("one total") };
        let reply = done.answer.clone().read::<SessionMarkAllRead>().unwrap();
        assert_eq!(reply.count.get(), 0);
        assert_eq!(reply.failures, cut.then(|| vec![super::super::record_of(c.a.model(), c.id_b).unwrap().name.clone()]));
    }
}

#[test]
fn first_job_rings_once_and_new_notices_share_the_limit_without_peer_actions() {
    let mut c = connected();
    c.a.watch(&mut c.win_a, &[ViewName::Notifications, ViewName::Jobs]);
    let mut v = jobs_view_with_last(None, None);
    let job = &mut v.jobs.as_mut().unwrap().jobs[0];
    job.unread = 1.into();
    job.owner_name = Some(line("Owner"));
    job.last.as_mut().unwrap().needs_you = Some(vec![line("/private/item")]);
    let notice = |n: u64| serde_json::from_value(serde_json::json!({"notice":NoticeId::here(n),"kind":"finished","title":"/private/item","read":false,"at":0,"session":"ses_5"})).unwrap();
    v.notifications = Some(deckhand_protocol::view::NotificationsView { rows: vec![notice(1)], unread: 1.into() });
    show(&mut c, 2, v.clone());
    show(&mut c, 3, v.clone());
    let rows = &c.win_a.views.views().notifications.as_ref().unwrap().rows;
    assert_eq!(rows.len(), 1);
    assert!(rows[0].title.as_str().contains("Owner"));
    v.notifications.as_mut().unwrap().rows = (2..30).rev().map(notice).collect();
    show(&mut c, 4, v);
    let rows = &c.win_a.views.views().notifications.as_ref().unwrap().rows;
    assert_eq!(rows.len(), 4);
    assert!(rows.iter().all(|r| r.session.is_none() && r.job.is_none() && !r.title.as_str().contains('/')));
}

#[test]
fn only_a_sent_request_can_ask_and_only_the_window_can_accept() {
    for accept in [false, true] {
        let mut c = connected();
        let mut page = c.a.browser();
        c.a.watch(&mut page, &[ViewName::Confirmations]);
        c.a.watch(&mut c.win_a, &[ViewName::Confirmations]);
        let cmd = SessionMarkUnread { session: SessionId::on(c.id_b, 4), tab: None, unread: true };
        c.a.asks(&mut page, cmd);
        assert_eq!(c.a.answer(&mut page), Heard::Pending);
        let req_id = c.a.model()[super::super::Machines].forwards.iter().next().unwrap().0.1;
        let remote = AcceptToken::told_to(
            Asker::UserElsewhere,
            CommandName::SessionMarkUnread,
            &Target::new(Reach::AllLocal, Is::Thing { started: false, taken_over: false }),
            Secret::new(["rem", "ote"].concat()),
        )
        .unwrap();
        let ask = NeedsConfirmation { ask: AskId::here(77), summary: Text::new("Confirm?").unwrap(), may_cancel: true, token: Some(remote.clone()), detail: None };
        let msg = CoreMessage::Result(ResultMessage { id: req_id, serial: 1.into(), needs: rev(c.b.model().engine.run().get(), 1), result: Said::NeedsConfirmation(ask) });
        assert!(c.a.tries(|cx| on_core_message(cx, c.id_b, c.a_to_b_gen.unwrap(), msg.clone(), 256).map_err(|e| e.0)).is_err());
        assert!(c.a.question(&mut c.win_a).is_none());
        assert!(matches!(&take(&mut c)[..],[ClientMessage::Command(it)] if it.id == req_id));
        c.a.tries(|cx| on_core_message(cx, c.id_b, c.a_to_b_gen.unwrap(), msg, 256).map_err(|e| e.0)).unwrap();
        let (ask, words, local) = c.a.question(&mut c.win_a).unwrap();
        assert_ne!(remote, local);
        assert!(words.contains(super::super::record_of(c.a.model(), c.id_b).unwrap().name.as_str()));
        c.a.hears(&mut page);
        let Asked::Confirm(q) = &page.views.views().confirmations.as_ref().unwrap().0[&ask].asked else { panic!() };
        assert!(q.may_cancel && q.token.is_none());
        c.a.asks(&mut page, ConfirmAccept { ask, token: local.clone() });
        assert!(matches!(c.a.answer(&mut page), Heard::Refused(_)));
        if accept {
            c.a.asks(&mut c.win_a, ConfirmAccept { ask, token: local });
            assert_eq!(c.a.answer(&mut c.win_a), Heard::Done);
            assert!(matches!(&take(&mut c)[..],[ClientMessage::Command(it)] if matches!(&it.command,Command::ConfirmAccept(it) if it.ask==AskId::here(77) && it.token == remote)));
        } else {
            c.a.asks(&mut page, ConfirmCancel { ask });
            assert_eq!(c.a.answer(&mut page), Heard::Done);
            assert!(matches!(&take(&mut c)[..],[ClientMessage::Command(it)] if matches!(&it.command,Command::ConfirmCancel(it) if it.ask==AskId::here(77))));
        }
    }
}

#[test]
fn visitor_is_scoped_and_home_withdrawal_precedes_the_next_command() {
    let mut c = connected();
    let mut agent = c.a.agent(7, Level::Free);
    c.a.may(7, Level::Free, Some(Reach::PairedMachines));
    let command = SessionMarkUnread { session: SessionId::on(c.id_b, 1), tab: None, unread: true };
    c.a.asks(&mut agent, command.clone());
    assert_eq!(c.a.answer(&mut agent), Heard::Pending);
    let messages = take(&mut c);
    assert!(matches!(&messages[..],[ClientMessage::AgentCommand(it)] if it.agent==AgentId::here(7)));
    c.b.turn(Event::Said { link: c.b_link_for_a.unwrap(), bytes: write(&messages[0]) });
    let visitor = AgentId::on(c.id_a, 7);
    assert!(policy::origin(c.b.model(), &visitor).is_some());
    assert!(policy::origin(c.b.model(), &AgentId::here(7)).is_none());
    c.pump_b_to_a();
    c.a.hears(&mut agent);
    c.a.asks(&mut agent, command);
    assert_eq!(c.a.answer(&mut agent), Heard::Pending);
    c.a.may(7, Level::Strict, Some(Reach::OwnSession));
    let messages = take(&mut c);
    assert!(!messages.is_empty());
    for msg in messages {
        assert!(matches!(msg, ClientMessage::Visitor(_)));
        c.b.turn(Event::Said { link: c.b_link_for_a.unwrap(), bytes: write(&msg) });
    }
    assert!(policy::rights_of(c.b.model(), &visitor).is_none());
    c.cut_a_to_b();
    c.a.may(7, Level::Free, Some(Reach::PairedMachines));
    let remote = c.a.tries(|cx| super::super::adopt_connection(cx, c.id_b)).unwrap();
    c.a_to_b_gen = Some(remote.0);
    c.a.may(7, Level::Balanced, Some(Reach::PairedMachines));
    assert!(take(&mut c).is_empty(), "no visitor before Welcome");
    let link = c.b.connects(&crate::engine::io::Peer::Machine { machine: c.id_a });
    c.b.turn(Event::Said { link, bytes: deckhand_protocol::hello::write_hello(&remote.1) });
    let welcome = c.b.reads(link).remove(0);
    let messages = c.a.tries(|cx| on_core_message(cx, c.id_b, remote.0, welcome, 256).map_err(|e| e.0)).unwrap().send;
    assert!(matches!(messages.first(),Some(ClientMessage::Visitor(it)) if it.agent==AgentId::here(7) && it.rights.as_ref().unwrap().bounds.reach == Reach::PairedMachines));
}

#[test]
fn a_remote_start_uses_their_accounts_and_only_user_flags() {
    use deckhand_protocol::id::ProjectId;
    let mut c = connected();
    c.a.watch(&mut c.win_a, &[ViewName::Start]);
    let mut picture = Views { start: Some(serde_json::from_value(serde_json::json!({"everywhere":[],"projects":[]})).unwrap()), ..Views::default() };
    show(&mut c, 2, picture.clone());
    assert!(c.win_a.views.views().start.as_ref().unwrap().machines.as_ref().unwrap()[0].rows.is_empty());
    let start = picture.start.as_mut().unwrap();
    start.everywhere.push(serde_json::from_value(serde_json::json!({"harness":"codex","name":"Codex","state":"ready","account":"work"})).unwrap());
    let expected = start.everywhere.clone();
    show(&mut c, 3, picture);
    assert_eq!(c.win_a.views.views().start.as_ref().unwrap().machines.as_ref().unwrap()[0].rows, expected);
    let project = ProjectId::on(c.id_b, 1);
    let command: Command =
        serde_json::from_value(serde_json::json!({"type":"agent.start","harness":"codex","place":{"kind":"session","project":project},"flags":["--model","one two"],"launch_revision":"chosen"}))
            .unwrap();
    let mut page = c.a.browser();
    c.a.asks(&mut page, command.clone());
    assert_eq!(c.a.answer(&mut page), Heard::Pending);
    let [ClientMessage::Command(sent)] = &take(&mut c)[..] else { panic!() };
    let mut local = command.clone();
    deckhand_protocol::id::addressed_to(c.id_b, &mut local).unwrap();
    assert_eq!(sent.command, local);
    let mut agent = c.a.agent(4, Level::Free);
    c.a.may(4, Level::Free, Some(Reach::PairedMachines));
    c.a.asks(&mut agent, command);
    assert!(matches!(c.a.answer(&mut agent), Heard::Refused(_)));
    assert!(take(&mut c).is_empty());
}

#[test]
fn only_the_native_window_reviews_a_named_remote_package_service_or_log() {
    use deckhand_protocol::{
        command::automation::{PluginApprove, ServiceLogs, ServiceSave},
        id::{PluginId, ServiceId},
        text::Sha256,
    };
    let mut c = connected();
    let mut page = c.a.browser();
    let mut plugin = PluginId::named("example").unwrap();
    plugin.machine = Some(c.id_b);
    let mut service = ServiceId::named("example").unwrap();
    service.machine = Some(c.id_b);
    for command in [
        Command::from(PluginApprove { plugin, package: Sha256([0; 32]) }),
        ServiceSave { service: Some(service.clone()), toml: Text::new("").unwrap(), hash: None }.into(),
        ServiceLogs { service, after: None, max_bytes: None, log: None }.into(),
    ] {
        c.a.asks(&mut page, command.clone());
        assert!(matches!(c.a.answer(&mut page), Heard::Refused(_)));
        c.a.asks(&mut c.win_a, command);
        let (ask, words, _) = c.a.question(&mut c.win_a).unwrap();
        assert!(words.contains(super::super::record_of(c.a.model(), c.id_b).unwrap().name.as_str()));
        c.a.asks(&mut c.win_a, ConfirmCancel { ask });
        c.a.hears(&mut c.win_a);
        assert!(take(&mut c).is_empty());
    }
}

#[test]
fn a_remote_log_waits_for_its_view_but_never_enters_the_hub_journal() {
    use deckhand_protocol::{
        command::automation::{ServiceLogs, ServiceLogsReply},
        id::ServiceId,
        message::{Final, Finished, StreamPlace},
    };
    let mut c = connected();
    let mut service = ServiceId::named("u/printer").unwrap();
    service.machine = Some(c.id_b);
    let id = c.a.asks(&mut c.win_a, ServiceLogs { service, after: None, max_bytes: None, log: None });
    let (ask, _, token) = c.a.question(&mut c.win_a).unwrap();
    c.a.asks(&mut c.win_a, ConfirmAccept { ask, token });
    c.a.hears(&mut c.win_a);
    let [ClientMessage::Command(request)] = &take(&mut c)[..] else { panic!("one remote request") };
    let text = "private-service-output\n";
    let bytes = (text.len() as u32).into();
    let from = StreamPlace { run: "printer".into(), offset: 0.into() };
    let reply = ServiceLogsReply { text: text.into(), next: StreamPlace { offset: bytes, ..from.clone() }, from, bytes, path: None, gap: false, after: None };
    let needs = rev(c.b.model().engine.run().get(), 101);
    let msg = CoreMessage::Finished(Finished { id: request.id, serial: 1.into(), needs, answer: Final::ok::<ServiceLogs>(&reply) });
    let deliver = |c: &mut TwoCores, msg: CoreMessage| {
        let len = write(&msg).len();
        c.a.tries(|cx| on_core_message(cx, c.id_b, c.a_to_b_gen.unwrap(), msg, len).map_err(|e| e.0)).unwrap()
    };
    assert!(deliver(&mut c, msg).released.is_empty());
    assert!(c.a.hears(&mut c.win_a).is_empty());
    let clean = |c: &TwoCores| !c.a.there.0.borrow().store.values().any(|row| row.contains(text.trim()));
    assert!(c.a.there.0.borrow().store.keys().any(|(table, _)| table == "machines_journal"));
    assert!(clean(&c), "even an unreleased reply must stay out of the journal");
    TwoCores::snapshot_store(&mut c.a);
    let released = deliver(&mut c, CoreMessage::ViewFull(ViewFull { at: needs, views: Views::default() }));
    assert_eq!(released.released.len(), 1);
    let shown = c.a.hears(&mut c.win_a).into_iter().find_map(|msg| match msg {
        CoreMessage::Finished(done) if done.id == id => Some(done.answer.read::<ServiceLogs>().unwrap()),
        _ => None,
    });
    assert_eq!(shown, Some(reply));
    assert!(clean(&c));

    // A hub restored from the held state still knows this ended. It never gets the text again.
    use deckhand_protocol::command::{Replied, desk::RequestOutcomeReply};
    c.cut_a_to_b();
    c.a.restart(Ends::PutBack);
    c.win_a = c.a.window();
    c.connect_a_to_b();
    let [(remote, RequestOutcomeReply::Done(done))] = &c.reconciled_on_a[..] else { panic!("one completed command") };
    assert_eq!(*remote, request.id);
    assert_eq!(*done.answer, Replied::Untold("service.logs".into()));
    assert!(clean(&c));
}

#[test]
fn mirrored_plugin_data_stays_out_of_browser_snapshots_and_deltas() {
    let mut c = connected();
    let mut browser = c.a.browser();
    c.a.watch(&mut c.win_a, &[ViewName::Plugins]);
    for n in [1, 2] {
        let canary = format!("store-only-{n}");
        let name = format!("Remote {n}");
        let plugins = serde_json::from_value(serde_json::json!({"sample": {
            "about":{"plugin":"sample", "name":name, "version":"1", "package":"ab".repeat(32), "state":"running", "capabilities":["display"], "errors":0},
            "shown":{"bars":[],"styles":[],"actions":[]}, "data":{"private":canary}
        }}))
        .unwrap();
        show(&mut c, n, Views { plugins: Some(plugins), ..Views::default() });
        if n == 1 {
            c.a.watch(&mut browser, &[ViewName::Plugins]);
        } else {
            c.a.hears(&mut browser);
        }
        let window = &c.win_a.views.views().plugins.as_ref().unwrap().0;
        let (id, row) = window.first_key_value().unwrap();
        assert_eq!(id.machine, Some(c.id_b));
        assert_eq!(serde_json::json!(row.data.0["private"]), canary);
        let page = &browser.views.views().plugins.as_ref().unwrap().0[id];
        assert_eq!(page.about.name.as_str(), name);
        assert_eq!(page.shown, row.shown);
        assert!(page.data.0.is_empty());
    }
}

#[test]
fn an_unapproved_plugin_action_is_never_a_user_command() {
    use deckhand_protocol::{id::PluginId, plugin::PluginCall, text::Sha256};
    let mut c = connected();
    let mut plugin = PluginId::named("example").unwrap();
    plugin.machine = Some(c.id_b);
    let call = PluginCall { generation: None, plugin, package: Sha256([1; 32]), action: line("show"), args: None, session: None };
    c.a.asks(&mut c.win_a, call);
    assert_eq!(c.a.answer(&mut c.win_a), Heard::Pending);
    let [ClientMessage::PluginCommand(it)] = &take(&mut c)[..] else { panic!() };
    assert!(it.call.plugin.machine.is_none());
    c.b.turn(Event::Said { link: c.b_link_for_a.unwrap(), bytes: write(&ClientMessage::PluginCommand(it.clone())) });
    c.pump_b_to_a();
    assert!(matches!(c.a.answer(&mut c.win_a),Heard::Finished(it) if matches!(*it,Heard::Refused(_))));
}

#[test]
fn only_local_readers_with_paired_reach_see_or_hear_a_remote_ring() {
    use crate::{
        activity::{self, Notice},
        engine::testing::the_machine,
    };
    use deckhand_protocol::{
        caller::Caller,
        command::desk::{NoticeKind, NoticeList},
        id::MachineId,
        message::{EventsSubscribe, Happened},
    };
    let mut c = visitors();
    let (peer, hello) = the_machine(c.id_a);
    let mut peer = c.b.opens(peer, hello).unwrap();
    c.a.may(7, Level::Free, Some(Reach::PairedMachines));
    let mut token = crate::engine::testing::for_agent(7);
    let guest = AgentId::on(c.id_a, 7);
    let mut rights = policy::rights_of(c.a.model(), &AgentId::here(7)).unwrap().clone();
    rights.bounds = rights.all();
    rights.set.clear();
    c.b.does(|cx| {
        policy::begins(cx, guest, policy::Origin::new(policy::StartedBy::Elsewhere(Default::default()), None, deckhand_protocol::agent::Confinement::None, false)).unwrap();
        policy::visits(cx, &guest, rights);
        activity::clear(cx, |_| true);
    });
    token.caller = Caller::Agent { agent: guest, role: deckhand_protocol::caller::AgentRole::TabAgent };
    let mut visiting = c.b.program(token);
    let mut local = c.b.agent(8, Level::Free);
    c.b.may(8, Level::Free, Some(Reach::AllLocal));
    let mut allowed = c.b.agent(9, Level::Free);
    c.b.may(9, Level::Free, Some(Reach::PairedMachines));
    for who in [&mut peer, &mut local, &mut visiting, &mut allowed] {
        c.b.watch(who, &[ViewName::Notifications]);
        c.b.says(who, &ClientMessage::EventsSubscribe(EventsSubscribe { only: None, session: None, project: None, harness: None, since: None }));
    }
    c.b.does(|cx| {
        activity::ring(cx, Notice { by: Some(Caller::UserElsewhere { machine: MachineId([3; 8]) }), ..Notice::new(NoticeKind::Finished, "remote") });
        // Attributed notices are normally silent. Exercise the event filter with the very same row.
        let row = activity::bell(&cx.see()).next().unwrap();
        cx.rang(row);
    });
    for (who, expected) in [(&mut peer, 0), (&mut local, 0), (&mut visiting, 0), (&mut allowed, 1)] {
        let events = c.b.hears(who).into_iter().filter(|m| matches!(m, CoreMessage::Event(e) if matches!(e.what, Happened::NoticePosted(_)))).count();
        c.b.asks(who, NoticeList { after: None, limit: None });
        let reply = c.b.reply::<NoticeList>(who);
        let view = who.views.views().notifications.as_ref().unwrap();
        assert_eq!((events, reply.notices.len(), view.rows.len()), (expected, expected, expected), "{:?}", who.welcome.caller);
        assert_eq!((&view.rows, view.unread), (&reply.notices, reply.unread));
    }
}

#[test]
fn peer_sees_only_the_host_in_workspaces() {
    use crate::engine::testing::the_machine;
    let mut c = TwoCores::new();
    c.pair_both_and_reach();
    let (peer, hello) = the_machine(c.id_a);
    let mut peer = c.b.opens(peer, hello).unwrap();
    for (who, count) in [(&mut c.win_b, 1), (&mut peer, 0)] {
        c.b.watch(who, &[ViewName::Workspaces]);
        let ws = who.views.views().workspaces.as_ref().unwrap();
        assert_eq!((ws.here.machine, ws.machines.len()), (c.id_b, count));
    }
}

#[test]
fn remote_panel_approval_belongs_to_the_local_window() {
    use crate::engine::command::{Remote, remote};
    use deckhand_protocol::{command::automation::PluginApproveRemotePanel, error::ErrorCode, id::PluginId, text::Sha256};
    let mut c = connected();
    let mut plugin = PluginId::named("example").unwrap();
    plugin.machine = Some(c.id_b);
    let approved = PluginApproveRemotePanel { machine: c.id_b, plugin: plugin.clone(), package: Sha256([1; 32]) };
    let mut browser = c.a.browser();
    c.a.watch(&mut c.win_a, &[ViewName::Settings, ViewName::Confirmations]);
    c.a.asks(&mut c.win_a, approved.clone());
    assert_eq!(c.a.answer(&mut c.win_a), Heard::Refused(ErrorCode::Stale));
    assert_eq!(remote(CommandName::PluginApproveRemotePanel), Remote::Here);
    assert!(take(&mut c).is_empty());
    let snapshot = |hash: &str| Views {
        plugins: Some(
            serde_json::from_value(serde_json::json!({"example": {
                "about":{"plugin":"example", "name":"Example", "version":"1", "package":"01".repeat(32), "approved":hash.repeat(32),"state":"running", "capabilities":["display"], "errors":0},
                "shown":{"bars":[],"styles":[],"actions":[]}, "data":{}
            }}))
            .unwrap(),
        ),
        ..Views::default()
    };
    show(&mut c, 1, snapshot("02"));
    c.a.asks(&mut c.win_a, approved.clone());
    assert_eq!(c.a.answer(&mut c.win_a), Heard::Refused(ErrorCode::Stale));
    show(&mut c, 2, snapshot("01"));
    c.a.asks(&mut browser, approved.clone());
    assert!(matches!(c.a.answer(&mut browser), Heard::Refused(_)));
    let panels = |c: &TwoCores| c.win_a.views.views().settings.as_ref().unwrap().remote_panels.clone();
    assert!(panels(&c).is_empty());
    c.a.asks(&mut c.win_a, approved.clone());
    assert_eq!(c.a.answer(&mut c.win_a), Heard::Done);
    let kept = panels(&c);
    c.a.asks(&mut browser, deckhand_protocol::command::automation::PluginRevokeRemotePanel { package: approved.package });
    assert!(matches!(c.a.answer(&mut browser), Heard::Refused(_)));
    c.a.asks(&mut c.win_a, deckhand_protocol::command::automation::PluginRevokeRemotePanel { package: Sha256([2; 32]) });
    assert_eq!(c.a.answer(&mut c.win_a), Heard::Refused(ErrorCode::Stale));
    assert_eq!(panels(&c), kept);
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].plugin, plugin);
    assert_eq!(kept[0].machine, c.id_b);
    assert_eq!(kept[0].package, approved.package);
    assert_eq!(crate::plugins::approved_count(c.a.model()), 0);
    c.cut_a_to_b();
    c.a.restart(Ends::Killed);
    c.win_a = c.a.window();
    c.a.watch(&mut c.win_a, &[ViewName::Settings, ViewName::Confirmations]);
    assert_eq!(panels(&c), kept);
    let revoke = deckhand_protocol::command::automation::PluginRevokeRemotePanel { package: approved.package };
    c.a.asks(&mut c.win_a, revoke);
    assert_eq!(c.a.answer(&mut c.win_a), Heard::Done);
    assert!(panels(&c).is_empty());
    c.connect_a_to_b();
    show(&mut c, 3, snapshot("01"));
    c.a.asks(&mut c.win_a, approved);
    assert_eq!(c.a.answer(&mut c.win_a), Heard::Done);
    c.a.asks(&mut c.win_a, deckhand_protocol::command::desk::MachineRemove { machine: c.id_b });
    super::confirm_ok(&mut c.a, &mut c.win_a);
    assert!(panels(&c).is_empty());
}

#[test]
fn a_remote_session_or_tab_but_not_a_child_counts_as_beside() {
    let c = connected();
    for (kind, beside) in [("session", true), ("tab", true), ("child", false)] {
        let command = serde_json::from_value(serde_json::json!({"type":"agent.start","harness":"pi","place":{"kind":kind}})).unwrap();
        assert_eq!(super::super::about(c.a.model(), c.id_b, &command).is, Is::NewAgent { beside, started: false, other_account: false });
    }
}

fn visitors() -> TwoCores {
    use crate::engine::Handle;
    use deckhand_protocol::{
        command::desk::PolicySet,
        which::{Place, Yes},
    };
    let mut c = connected();
    c.b.does(|cx| {
        for change in crate::probe::bounds(Some(Reach::AllLocal)) {
            drop(PolicySet { place: Place::Default(Yes), change }.run(cx).unwrap());
        }
    });
    c
}

fn visit(c: &mut TwoCores, n: u64) {
    let mut agent = c.a.program(crate::engine::testing::for_agent(n));
    c.a.asks(&mut agent, SessionMarkUnread { session: SessionId::on(c.id_b, 1), tab: None, unread: true });
    assert_eq!(c.a.answer(&mut agent), Heard::Pending);
    for msg in take(c) {
        c.b.turn(Event::Said { link: c.b_link_for_a.unwrap(), bytes: write(&msg) });
    }
    c.pump_b_to_a();
    assert!(policy::rights_of(c.b.model(), &AgentId::on(c.id_a, n)).is_some());
}

fn child(parent: AgentId, project: u64) -> policy::Origin {
    let by = policy::StartedBy::Agent { agent: parent, place: Reach::AllLocal, beside: false, for_job: false, asked: None };
    policy::Origin::new(by, Some(deckhand_protocol::id::ProjectId::here(project)), deckhand_protocol::agent::Confinement::None, true)
}

#[test]
fn removal_after_repair_still_revokes_the_visitor_and_its_child() {
    use deckhand_protocol::command::desk::MachineRemove;
    let mut c = visitors();
    c.a.may(7, Level::Free, Some(Reach::PairedMachines));
    let parent = AgentId::on(c.id_a, 7);
    let kid = AgentId::here(8);
    for round in 0..2 {
        if round == 1 {
            c.pair_both();
            c.connect_a_to_b();
        }
        visit(&mut c, 7);
        if round == 0 {
            c.b.tries(|cx| policy::begins(cx, kid, child(parent, 8))).unwrap();
        }
        assert!(policy::rights_of(c.b.model(), &kid).is_some());
        c.cut_a_to_b();
        c.a.asks(&mut c.win_a, MachineRemove { machine: c.id_b });
        super::confirm_ok(&mut c.a, &mut c.win_a);
        c.b.asks(&mut c.win_b, MachineRemove { machine: c.id_a });
        super::confirm_ok(&mut c.b, &mut c.win_b);
        assert!([parent, kid].iter().all(|id| policy::rights_of(c.b.model(), id).is_none()), "removal {round}");
    }
}

#[test]
fn forgotten_visitors_release_both_slots_even_if_the_withdrawal_is_lost() {
    for lost in [false, true] {
        let mut c = visitors();
        for n in [7, 8] {
            c.a.may(n, Level::Free, Some(Reach::PairedMachines));
            visit(&mut c, n);
        }
        c.a.does(|cx| policy::forgotten(cx, &AgentId::here(7)));
        let messages = take(&mut c);
        assert!(messages.iter().any(|msg| matches!(msg,ClientMessage::Visitor(v) if v.agent == AgentId::here(7) && v.rights.is_none())));
        if lost {
            c.cut_a_to_b();
            c.connect_a_to_b();
        } else {
            for msg in messages {
                c.b.turn(Event::Said { link: c.b_link_for_a.unwrap(), bytes: write(&msg) });
            }
        }
        assert!(policy::rights_of(c.b.model(), &AgentId::on(c.id_a, 7)).is_none());
        assert!(policy::rights_of(c.b.model(), &AgentId::on(c.id_a, 8)).is_some());
        for (desk, table) in [(&c.a, "machines_visited"), (&c.b, "machines_visitors")] {
            assert_eq!(desk.there.0.borrow().store.keys().filter(|(t, _)| t == table).count(), 1, "{table}");
        }
    }
}

#[test]
fn resuming_confined_and_unlinking_projects_refresh_visitors_without_a_policy_edit() {
    use deckhand_protocol::{agent::Confinement, id::ProjectId};
    let mut c = visitors();
    c.a.may(7, Level::Free, Some(Reach::PairedMachines));
    // The child's project allows reaching paired machines as well.
    c.a.may(9, Level::Free, Some(Reach::PairedMachines));
    let parent = AgentId::here(7);
    let kid = AgentId::here(8);
    c.a.does(|cx| policy::near(cx, [((ProjectId::here(7), ProjectId::here(9)), Reach::LinkedProjects)].into()));
    c.a.tries(|cx| policy::begins(cx, kid, child(parent, 9))).unwrap();
    visit(&mut c, 8);
    let mut resumed = child(parent, 9);
    resumed.confinement = Confinement::ReadOnly;
    c.a.tries(|cx| policy::begins(cx, kid, resumed)).unwrap();
    assert!(matches!(&take(&mut c)[..], [ClientMessage::Visitor(it)] if it.agent == kid && it.rights.as_ref().unwrap().bounds.confinement == Confinement::ReadOnly));
    c.a.may(7, Level::Free, Some(Reach::LinkedProjects));
    assert!(matches!(&take(&mut c)[..], [ClientMessage::Visitor(it)] if it.rights.is_some()));
    c.a.does(|cx| policy::near(cx, Default::default()));
    assert!(matches!(&take(&mut c)[..], [ClientMessage::Visitor(it)] if it.agent == kid && it.rights.is_none()));
}

#[test]
fn visiting_agent_confirmation_is_refused_at_both_ends() {
    use deckhand_protocol::{
        agent::Confinement,
        caller::{AgentRole, Caller},
        error::ErrorCode,
    };
    for remote in [true, false] {
        let mut c = visitors();
        let role = AgentRole::Atlas;
        let id = AgentId::here(7);
        let mut token = crate::engine::testing::for_agent(7);
        token.caller = Caller::Agent { agent: id, role };
        c.a.tries(|cx| policy::begins(cx, id, policy::Origin::new(policy::StartedBy::User { role, asked: None }, None, Confinement::None, true))).unwrap();
        let mut agent = c.a.program(token);
        let Command::TerminalSendText(mut command) = crate::probe::a_script("set work gone") else { panic!() };
        command.tab.machine = Some(c.id_b);
        c.a.asks(&mut agent, command);
        assert_eq!(c.a.answer(&mut agent), Heard::Pending);
        let ClientMessage::AgentCommand(sent) = take(&mut c).pop().unwrap() else { panic!() };
        if remote {
            // Atlas would need the local user's yes before this loss.
            c.b.does(|cx| cx.model[crate::probe::Probe].set("lost", "work"));
            c.b.turn(Event::Said { link: c.b_link_for_a.unwrap(), bytes: write(&ClientMessage::AgentCommand(sent)) });
            assert!(c.b.question(&mut c.win_b).is_none());
            c.pump_b_to_a();
            assert!(matches!(&c.delivered_on_a[..], [it] if matches!(&it.answer, deckhand_protocol::message::Final::Refused(no) if no.refusal.code() == ErrorCode::UserOnly)));
        } else {
            let ask = NeedsConfirmation { ask: AskId::here(77), summary: Text::new("Confirm?").unwrap(), may_cancel: true, token: None, detail: None };
            let msg = CoreMessage::Result(ResultMessage { id: sent.id, serial: 1.into(), needs: rev(c.b.model().engine.run().get(), 1), result: Said::NeedsConfirmation(ask) });
            c.a.tries(|cx| on_core_message(cx, c.id_b, c.a_to_b_gen.unwrap(), msg, 256).map_err(|e| e.0)).unwrap();
        }
        c.a.hears(&mut c.win_a);
        assert!(c.win_a.views.views().confirmations.as_ref().unwrap().0.is_empty());
        assert_eq!(c.a.answer(&mut agent), Heard::Finished(Box::new(Heard::Refused(ErrorCode::UserOnly))));
    }
}

#[test]
fn mark_all_read_adds_peer_counts_after_clamping_each_one() {
    use crate::machines::{Machines, PublicKey, Record, adopt_connection, take_all_pending_effects};
    use deckhand_protocol::{
        command::desk::CountReply,
        id::MachineId,
        message::{Final, Finally},
    };
    let mut c = connected();
    let third = MachineId([3; 8]);
    let peer = super::super::record_of(c.a.model(), c.id_b).unwrap().clone();
    c.a.does(|cx| {
        cx.model[Machines].records.insert(third, Record { machine: third, name: line("Other"), public_key: PublicKey([3; 32]), ..peer });
    });
    let generation = c.a.tries(|cx| adopt_connection(cx, third)).unwrap().0;
    for msg in [CoreMessage::Welcome(super::r3::make_welcome(third, 1, 3, None)), CoreMessage::ViewFull(ViewFull { at: rev(1, 1), views: Views::default() })] {
        c.a.tries(|cx| on_core_message(cx, third, generation, msg, 256).map_err(|e| e.0)).unwrap();
    }
    c.a.asks(&mut c.win_a, SessionMarkAllRead {});
    assert_eq!(c.a.answer(&mut c.win_a), Heard::Pending);
    for effect in c.a.tries(|cx| Ok(take_all_pending_effects(cx))).unwrap() {
        let LinkEffect::Send { machine, conn_gen, messages } = effect else { continue };
        let [ClientMessage::Command(it)] = &messages[..] else { panic!() };
        let (epoch, count) = if machine == third { (1, 1u32 << 21) } else { (c.b.model().engine.run().get(), 7) };
        let answer = Final::ok::<SessionMarkAllRead>(&CountReply { count: count.into(), failures: None });
        let msg = CoreMessage::Result(ResultMessage { id: it.id, serial: 1.into(), needs: rev(epoch, 1), result: Said::Final(Finally { answer }) });
        c.a.tries(|cx| on_core_message(cx, machine, conn_gen, msg, 256).map_err(|e| e.0)).unwrap();
    }
    let [CoreMessage::Finished(done)] = &c.a.hears(&mut c.win_a)[..] else { panic!("one total") };
    let total = done.answer.clone().read::<SessionMarkAllRead>().unwrap();
    assert_eq!((total.count.get(), total.failures), ((1 << 20) + 7, None));
}

#[test]
fn archive_never_downgrades_and_a_cancel_stops_only_its_own_attempt() {
    use crate::machines::{record_of, switch_update, take_update, update_current, update_stopped};
    use deckhand_protocol::{command::desk::MachineUpdate, error::ErrorCode};
    for (version, managed) in [("1.10.0", true), ("1.11.0", true), ("1.9.0", false), ("dev", true), ("1.9.0", true)] {
        let mut c = TwoCores::with(Some(line("1.10.0")), Some(line(version)), managed, &crate::engine::testing::ALL);
        c.pair_both_and_reach();
        let machine = c.id_b;
        let start = MachineUpdate { machine, cancel: None };
        let cancel = MachineUpdate { machine, cancel: Some(true) };
        c.a.asks(&mut c.win_a, start.clone());
        assert_eq!(c.a.answer(&mut c.win_a), Heard::Refused(ErrorCode::MachineOffline));
        c.connect_a_to_b();
        let mut browser = c.a.browser();
        c.a.asks(&mut browser, start.clone());
        assert!(matches!(c.a.answer(&mut browser), Heard::Refused(_)));
        assert!(record_of(c.a.model(), machine).unwrap().update.is_none());
        c.a.asks(&mut c.win_a, start.clone());
        if version != "1.9.0" || !managed {
            assert_eq!(c.a.answer(&mut c.win_a), Heard::Refused(ErrorCode::NotNow));
            assert!(c.a.tries(|cx| Ok(take_update(cx))).unwrap().is_none());
            assert!(record_of(c.a.model(), machine).unwrap().update.is_none());
            continue;
        }
        assert_eq!(c.a.answer(&mut c.win_a), Heard::Done);
        c.a.asks(&mut c.win_a, cancel.clone());
        assert_eq!(c.a.answer(&mut c.win_a), Heard::Done);
        assert!(c.a.tries(|cx| Ok(take_update(cx))).unwrap().is_none());
        c.a.asks(&mut c.win_a, start.clone());
        assert_eq!(c.a.answer(&mut c.win_a), Heard::Done);
        let job = c.a.tries(|cx| Ok(take_update(cx).unwrap())).unwrap();
        assert!(update_current(c.a.model(), &job));
        c.a.asks(&mut c.win_a, start.clone());
        assert_eq!(c.a.answer(&mut c.win_a), Heard::Refused(ErrorCode::Busy));
        c.a.asks(&mut c.win_a, cancel.clone());
        assert_eq!(c.a.answer(&mut c.win_a), Heard::Done);
        assert!(!update_current(c.a.model(), &job));
        let peer = crate::machines::UpdatePeer { key: c.key_b, managed: true, os: job.os.clone(), arch: job.arch.clone(), version: Some(job.running) };
        assert!(c.a.tries(|cx| switch_update(cx, &job, &peer)).is_err());
        assert!(c.a.tries(|cx| Ok(update_stopped(cx, &job))).unwrap());
        c.a.asks(&mut c.win_a, start);
        assert_eq!(c.a.answer(&mut c.win_a), Heard::Done);
        let next = c.a.tries(|cx| Ok(take_update(cx).unwrap())).unwrap();
        assert!(!c.a.tries(|cx| Ok(update_stopped(cx, &job))).unwrap());
        for changed in [
            crate::machines::UpdatePeer { version: Some(next.version), ..peer.clone() },
            crate::machines::UpdatePeer { managed: false, ..peer.clone() },
            crate::machines::UpdatePeer { key: c.key_a, ..peer.clone() },
            crate::machines::UpdatePeer { arch: line("arm64"), ..peer.clone() },
        ] {
            assert!(c.a.tries(|cx| switch_update(cx, &next, &changed)).is_err());
        }
        assert!(update_current(c.a.model(), &next));
        c.a.tries(|cx| switch_update(cx, &next, &peer)).unwrap();
        c.a.asks(&mut c.win_a, cancel);
        assert_eq!(c.a.answer(&mut c.win_a), Heard::Refused(ErrorCode::NotNow));
        c.cut_a_to_b();
        c.a.restart(Ends::Killed);
        assert_eq!(record_of(c.a.model(), machine).unwrap().update.as_ref().unwrap().version, line("1.10.0"));
        assert!(c.a.tries(|cx| Ok(take_update(cx))).unwrap().is_none());
        c.connect_a_to_b();
        assert_eq!(record_of(c.a.model(), machine).unwrap().version, Some(line("1.9.0")));
        assert!(record_of(c.a.model(), machine).unwrap().update.is_none());
    }
}

#[test]
fn only_switching_survives_a_hub_restart() {
    use crate::machines::{UpdatePeer, switch_update, take_update, update::Stage};
    use deckhand_protocol::command::desk::MachineUpdate;
    for stage in [Stage::Queued, Stage::Sending, Stage::Cancelling, Stage::Switching] {
        let mut c = TwoCores::with(Some(line("1.10.0")), Some(line("1.9.0")), true, &crate::engine::testing::ALL);
        c.pair_both_and_reach();
        c.connect_a_to_b();
        c.a.watch(&mut c.win_a, &[ViewName::Workspaces]);
        let machine = c.id_b;
        let start = MachineUpdate { machine, cancel: None };
        let row = |c: &TwoCores| c.win_a.views.views().workspaces.as_ref().unwrap().machines[0].clone();
        let before = row(&c);
        assert_eq!(before.can_update, Some(true));
        c.a.asks(&mut c.win_a, start.clone());
        assert_eq!(c.a.answer(&mut c.win_a), Heard::Done);
        if stage != Stage::Queued {
            let job = c.a.tries(|cx| Ok(take_update(cx).unwrap())).unwrap();
            if stage == Stage::Cancelling {
                c.a.asks(&mut c.win_a, MachineUpdate { machine, cancel: Some(true) });
                assert_eq!(c.a.answer(&mut c.win_a), Heard::Done);
            } else if stage == Stage::Switching {
                let peer = UpdatePeer { key: c.key_b, managed: true, os: job.os.clone(), arch: job.arch.clone(), version: Some(job.running) };
                c.a.tries(|cx| switch_update(cx, &job, &peer)).unwrap();
            }
        }
        c.a.hears(&mut c.win_a);
        let active = row(&c);
        assert!(active.doing.is_some());
        assert_eq!(active.can_update, Some(false));
        // Kill without a disconnect, which would clean up the live transfer.
        c.a.restart(Ends::Killed);
        c.win_a = c.a.window();
        c.a.watch(&mut c.win_a, &[ViewName::Workspaces]);
        let switched = stage == Stage::Switching;
        assert_eq!(row(&c).doing, if switched { active.doing } else { None }, "{stage:?}");
        c.connect_a_to_b();
        c.a.hears(&mut c.win_a);
        let after = row(&c);
        assert_eq!(after.version, before.version);
        assert_eq!(after.doing, None);
        assert_eq!(after.can_update, Some(true));
        assert_eq!(after.problem, if switched { Some(line("The other machine did not confirm the requested update.")) } else { before.problem });
        c.a.asks(&mut c.win_a, start);
        assert_eq!(c.a.answer(&mut c.win_a), Heard::Done);
    }
}

#[test]
fn page_leases_are_loopback_only_and_close_with_their_generation() {
    use crate::machines::{page_bound, page_current, page_ended, take_page};
    use deckhand_protocol::{
        command::{
            desk::{MachineOpenPage, TabReply},
            pages::BrowserOpen,
        },
        error::ErrorCode,
        message::{CallWhat, Final},
    };
    let mut c = connected();
    let machine = c.id_b;
    let page = |path: &str| MachineOpenPage { machine, port: 8080.try_into().unwrap(), path: Some(line(path)) };
    let mut browser = c.a.browser();
    c.a.asks(&mut browser, page("a"));
    assert!(matches!(c.a.answer(&mut browser), Heard::Refused(_)));
    for invalid in ["//evil", "http://host", "a b", "user@example", "a\\b", "javascript:hello"] {
        c.a.asks(&mut c.win_a, page(invalid));
        assert_eq!(c.a.answer(&mut c.win_a), Heard::Refused(ErrorCode::BadArguments));
    }
    assert!(c.a.tries(|cx| Ok(take_page(cx))).unwrap().is_none());
    c.a.watch(&mut c.win_a, &[ViewName::Tabs]);
    let mut jobs = vec![];
    for _ in 0..16 {
        c.a.asks(&mut c.win_a, page("admin?q=only-here#menu"));
        assert_eq!(c.a.answer(&mut c.win_a), Heard::Pending);
        jobs.push(c.a.tries(|cx| Ok(take_page(cx).unwrap())).unwrap());
    }
    c.a.asks(&mut c.win_a, page("other"));
    assert_eq!(c.a.answer(&mut c.win_a), Heard::Refused(ErrorCode::QueueFull));
    let first = jobs[0];
    let port = 54321.try_into().unwrap();
    c.a.tries(|cx| page_bound(cx, first, port)).unwrap();
    let [CoreMessage::Call(call)] = &c.a.hears(&mut c.win_a)[..] else { panic!("one window call") };
    let CallWhat::Tab(open) = &call.what else { panic!() };
    let Command::BrowserOpen(ask) = &open.command else { panic!() };
    assert_eq!(ask.url.as_str(), "http://127.0.0.1:54321/admin?q=only-here#menu");
    assert_eq!(open.tab, first.tab);
    c.a.answers(&c.win_a, call.call, Final::ok::<BrowserOpen>(&TabReply { tab: first.tab, session: SessionId::here(1) }));
    assert_eq!(c.a.answer(&mut c.win_a), Heard::Finished(Box::new(Heard::Done)));
    assert!(page_current(c.a.model(), first));
    let tabs = &c.win_a.views.views().tabs.as_ref().unwrap().0;
    assert!(tabs.contains_key(&first.tab));
    assert!(!serde_json::to_string(tabs).unwrap().contains("only-here"));
    assert!(!format!("{:?}", c.a.there.0.borrow().store).contains("only-here"));
    c.cut_a_to_b();
    c.a.hears(&mut c.win_a);
    assert!(!c.win_a.views.views().tabs.as_ref().unwrap().0.contains_key(&first.tab));
    c.a.asks(&mut c.win_a, page(""));
    assert_eq!(c.a.answer(&mut c.win_a), Heard::Refused(ErrorCode::MachineOffline));
    c.connect_a_to_b();
    for job in jobs {
        assert!(!page_current(c.a.model(), job));
        assert!(c.a.tries(|cx| page_bound(cx, job, port)).is_err());
        c.a.does(|cx| page_ended(cx, job));
    }
}

fn pi_copy_source(text: &str) -> TwoCores {
    use crate::{
        model::place::Place,
        sessions::{self, ConversationsIn},
        workspace::testing::{adds, files, looks},
    };
    let mut c = TwoCores::pi();
    c.pair_both_and_reach();
    files(&c.a).folder("/work/site");
    adds(&mut c.a, &mut c.win_a, "/work/site").unwrap();
    let file = "/accounts/main/sessions/site/one.jsonl";
    files(&c.a).put(file, format!("{text}partial"));
    let root = ConversationsIn { harness: "pi".parse().unwrap(), account: None, folder: Place::new("/accounts/main/sessions").unwrap(), format: deckhand_files::transcript::Harness::Pi };
    c.a.does(|cx| sessions::conversations_in(cx, vec![root]));
    c.a.works("Discover(");
    while c.a.is_at_work("ReadChats(") {
        c.a.works("ReadChats(");
    }
    looks(&mut c.a);
    c
}

#[test]
fn pi_copy_matches_the_folder_not_the_renamed_project() {
    use crate::workspace::testing::{adds, files};
    use deckhand_protocol::{
        command::desk::{ConversationResumeCopy, ProjectRename},
        error::ErrorCode,
        id::ProjectId,
    };
    let header = "{\"type\":\"session\",\"id\":\"one\",\"cwd\":\"/work/site\",\"timestamp\":\"2026-02-03T01:02:03Z\"}\n";
    for (path, name, expected) in [("/else/site", "Site (Linux)", Heard::Done), ("/else/docs", "site", Heard::Refused(ErrorCode::BadArguments))] {
        let mut c = pi_copy_source(header);
        files(&c.b).folder(path);
        let local = adds(&mut c.b, &mut c.win_b, path).unwrap();
        c.b.asks(&mut c.win_b, ProjectRename { project: local, name: line(name) });
        assert_eq!(c.b.answer(&mut c.win_b), Heard::Done);
        c.connect_a_to_b();
        c.a.watch(&mut c.win_a, &[ViewName::Projects]);
        let project = ProjectId::on(c.id_b, local.local);
        let row = &c.win_a.views.views().projects.as_ref().unwrap().0[&project];
        assert_eq!(row.name, line(name));
        let args = ConversationResumeCopy {
            conversation: ConversationId::named("one").unwrap(),
            project,
            to: c.id_b,
            folder: Some(row.folder.clone()),
            core: Some(line(&c.b.model().engine.run().get().to_string())),
        };
        c.a.asks(&mut c.win_a, args);
        assert_eq!(c.a.answer(&mut c.win_a), Heard::Pending);
        c.a.works("ReadPi");
        let [msg] = &take(&mut c)[..] else { panic!("one piece") };
        c.b.turn(Event::Said { link: c.b_link_for_a.unwrap(), bytes: write(msg) });
        c.b.works("SavePi");
        c.pump_b_to_a();
        assert_eq!(c.a.answer(&mut c.win_a), Heard::Finished(Box::new(expected)));
    }
}

#[test]
fn a_whole_pi_copy_is_private_and_retries_reuse_the_dormant_session() {
    use crate::workspace::testing::{adds, files, looks};
    use deckhand_protocol::{
        command::desk::{ConversationReceiveCopy, ConversationResumeCopy},
        id::ProjectId,
    };
    let header = "{\"type\":\"session\",\"id\":\"one\",\"cwd\":\"/work/site\",\"timestamp\":\"2026-02-03T01:02:03Z\"}\n";
    let text = format!("{header}{{\"type\":\"message\",\"text\":\"private-transcript-{}\"}}\n", "z".repeat(1 << 20));
    let mut c = pi_copy_source(&text);
    files(&c.b).folder("/else/site");
    let local = adds(&mut c.b, &mut c.win_b, "/else/site").unwrap();
    c.connect_a_to_b();
    c.a.watch(&mut c.win_a, &[ViewName::Projects, ViewName::Sessions]);
    let project = ProjectId::on(c.id_b, local.local);
    let folder = c.win_a.views.views().projects.as_ref().unwrap().0[&project].folder.clone();
    let args = ConversationResumeCopy { conversation: ConversationId::named("one").unwrap(), project, to: c.id_b, folder: Some(folder), core: Some(line(&c.b.model().engine.run().get().to_string())) };
    let mut browser = c.a.browser();
    c.a.asks(&mut browser, args.clone());
    assert!(matches!(c.a.answer(&mut browser), Heard::Refused(_)));
    for wrong in [ConversationResumeCopy { core: None, ..args.clone() }, ConversationResumeCopy { folder: None, ..args.clone() }, ConversationResumeCopy { project: local, ..args.clone() }] {
        c.a.asks(&mut c.win_a, wrong);
        assert!(matches!(c.a.answer(&mut c.win_a), Heard::Refused(_)));
        assert!(take(&mut c).is_empty());
    }
    let mut previous = None;
    for _ in 0..2 {
        c.a.hears(&mut c.win_a);
        let args = ConversationResumeCopy {
            core: Some(line(&c.b.model().engine.run().get().to_string())),
            folder: Some(c.win_a.views.views().projects.as_ref().unwrap().0[&project].folder.clone()),
            ..args.clone()
        };
        c.a.asks(&mut c.win_a, args);
        assert_eq!(c.a.answer(&mut c.win_a), Heard::Pending);
        c.a.works("ReadPi");
        let mut sent = Vec::new();
        for last in [false, true] {
            use base64::{Engine as _, prelude::BASE64_STANDARD};
            let [msg @ ClientMessage::Command(req)] = &take(&mut c)[..] else { panic!("one piece") };
            let Command::ConversationReceiveCopy(part) = &req.command else { panic!() };
            assert_eq!(part.project, local);
            assert_eq!(part.offset.get(), sent.len() as u64);
            assert_eq!(part.last, Some(last));
            sent.extend(BASE64_STANDARD.decode(&part.data).unwrap());
            if !last {
                c.b.asks(&mut c.win_b, part.clone());
                assert!(matches!(c.b.answer(&mut c.win_b), Heard::Refused(_)));
            }
            c.b.turn(Event::Said { link: c.b_link_for_a.unwrap(), bytes: write(msg) });
            if last {
                c.b.works("SavePi");
            }
            c.pump_b_to_a();
            let reply = c.delivered_on_a.last().unwrap().answer.clone().read::<ConversationReceiveCopy>().unwrap();
            assert_eq!(reply.session.is_some(), last);
        }
        assert_eq!(sent.len(), text.len());
        assert!(sent == text.as_bytes());
        let [CoreMessage::Finished(done)] = &c.a.hears(&mut c.win_a)[..] else { panic!("one final answer") };
        let id = done.answer.clone().read::<ConversationResumeCopy>().unwrap().session;
        assert_eq!(id.machine, Some(c.id_b));
        let row = &c.win_a.views.views().sessions.as_ref().unwrap().0[&id];
        assert_eq!(row.project, Some(project));
        assert!(row.conversation.is_some());
        if let Some(first) = previous {
            assert_eq!(id, first);
        }
        previous = Some(id);
        for desk in [&c.a, &c.b] {
            assert!(!format!("{:?}", desk.there.0.borrow().store).contains("private-transcript"));
        }
        c.cut_a_to_b();
        c.b.restart(Ends::Killed);
        c.win_b = c.b.window();
        looks(&mut c.b);
        assert!(crate::workspace::is_here(c.b.model(), local));
        c.connect_a_to_b();
    }
}

#[test]
fn a_rejected_piece_preserves_the_receivers_prefix_and_idle_copies_expire() {
    use crate::workspace::testing::{adds, files};
    use base64::{Engine as _, prelude::BASE64_STANDARD};
    use deckhand_protocol::{command::desk::ConversationReceiveCopy, error::ErrorCode};
    let mut c = TwoCores::pi();
    c.pair_both_and_reach();
    c.connect_a_to_b();
    files(&c.b).folder("/work/site");
    let project = adds(&mut c.b, &mut c.win_b, "/work/site").unwrap();
    c.pump_b_to_a();
    let header = "{\"type\":\"session\",\"id\":\"one\",\"cwd\":\"/work/site\"}\n";
    let start = ConversationReceiveCopy { project, harness: "pi".parse().unwrap(), conversation: line("one"), offset: 0.into(), data: BASE64_STANDARD.encode(header), last: Some(false) };
    let end = ConversationReceiveCopy { offset: (header.len() as u32).into(), data: BASE64_STANDARD.encode("{\"type\":\"message\"}\n"), last: Some(true), ..start.clone() };
    let submit = |c: &mut TwoCores, piece: ConversationReceiveCopy| {
        let id = c.send_a_to_b(piece.into());
        if c.b.is_at_work("SavePi") {
            c.b.works("SavePi");
        }
        c.pump_b_to_a();
        let got = c.delivered_on_a.last().unwrap();
        assert_eq!(got.id, id);
        got.answer.clone().read::<ConversationReceiveCopy>().map(|r| r.session).map_err(|why| why.code())
    };
    for invalid in [ConversationReceiveCopy { data: "???".into(), ..start.clone() }, ConversationReceiveCopy { harness: "claude".parse().unwrap(), ..start.clone() }, end.clone()] {
        assert_eq!(submit(&mut c, invalid), Err(ErrorCode::BadArguments));
    }
    assert_eq!(submit(&mut c, ConversationReceiveCopy { data: BASE64_STANDARD.encode(vec![b'x'; (1 << 20) + 1]), ..start.clone() }), Err(ErrorCode::TooLarge));
    assert_eq!(submit(&mut c, ConversationReceiveCopy { offset: (256u32 << 20).into(), ..start.clone() }), Err(ErrorCode::TooLarge));
    assert_eq!(submit(&mut c, start.clone()), Ok(None));
    assert_eq!(submit(&mut c, start.clone()), Ok(None));
    assert_eq!(submit(&mut c, ConversationReceiveCopy { offset: 1.into(), ..end.clone() }), Err(ErrorCode::BadArguments));
    assert_eq!(submit(&mut c, ConversationReceiveCopy { data: BASE64_STANDARD.encode("other"), ..start.clone() }), Err(ErrorCode::BadArguments));
    assert_eq!(submit(&mut c, ConversationReceiveCopy { data: BASE64_STANDARD.encode("{bad json}\n"), ..end.clone() }), Err(ErrorCode::BadArguments));
    let session = submit(&mut c, end.clone()).unwrap().unwrap();
    assert_eq!(submit(&mut c, end.clone()), Ok(Some(session)));
    let mut second = start.clone();
    second.conversation = line("two");
    assert_eq!(submit(&mut c, second), Ok(None));
    assert_eq!(submit(&mut c, start.clone()), Err(ErrorCode::Busy));
    c.b.later(std::time::Duration::from_secs(61));
    assert_eq!(submit(&mut c, start.clone()), Ok(None));
    c.cut_a_to_b();
    c.connect_a_to_b();
    assert_eq!(submit(&mut c, end), Err(ErrorCode::BadArguments));
}

#[test]
fn the_pinned_update_door_accepts_only_a_newer_archive_and_never_commands() {
    use crate::machines::{UpdatePeer, adopt_connection, dispatch_on_link, record_of, switch_update, take_update, update_current, update_hello};
    use deckhand_protocol::command::desk::MachineUpdate;
    let mut c = TwoCores::with(Some(line("1.1.0")), None, false, &crate::engine::testing::ALL);
    c.pair_both();
    let machine = c.id_b;
    let (generation, _) = c.a.tries(|cx| adopt_connection(cx, machine)).unwrap();
    let mut peer = UpdatePeer { key: c.key_a, version: Some("1.0.0".parse().unwrap()), managed: true, os: line("linux"), arch: line("x86_64") };
    assert!(c.a.tries(|cx| update_hello(cx, machine, generation, peer.clone())).is_err());
    peer.key = c.key_b;
    c.a.tries(|cx| update_hello(cx, machine, generation, peer.clone())).unwrap();
    assert!(c.a.tries(|cx| dispatch_on_link(cx, machine, generation, SessionMarkAllRead {}.into())).is_err());
    let welcome = CoreMessage::Welcome(super::r3::make_welcome(machine, 1, 1, None));
    assert!(c.a.tries(|cx| on_core_message(cx, machine, generation, welcome, 256).map_err(|e| e.0)).unwrap().ignored);
    c.a.asks(&mut c.win_a, MachineUpdate { machine, cancel: None });
    assert_eq!(c.a.answer(&mut c.win_a), Heard::Done);
    let job = c.a.tries(|cx| Ok(take_update(cx).unwrap())).unwrap();
    c.a.tries(|cx| switch_update(cx, &job, &peer)).unwrap();
    let (next, _) = c.a.tries(|cx| adopt_connection(cx, machine)).unwrap();
    assert!(!update_current(c.a.model(), &job));
    peer.version = Some(job.version);
    assert!(c.a.tries(|cx| update_hello(cx, machine, generation, peer.clone())).is_err());
    assert!(record_of(c.a.model(), machine).unwrap().update.is_some());
    c.a.tries(|cx| update_hello(cx, machine, next, peer)).unwrap();
    let record = record_of(c.a.model(), machine).unwrap();
    assert!(record.update.is_none());
    assert_eq!(record.version, Some(line("1.1.0")));
}
