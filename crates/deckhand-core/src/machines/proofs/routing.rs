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
    c.a.asks(&mut c.win_a, PluginApproveRemotePanel { machine: c.id_b, plugin, package: Sha256([1; 32]) });
    // The local plugin handler is not built yet. It must be reached rather than refusing at the forwarding gate.
    assert_eq!(c.a.answer(&mut c.win_a), Heard::Refused(ErrorCode::Unsupported));
    assert_eq!(remote(CommandName::PluginApproveRemotePanel), Remote::Here);
    assert!(take(&mut c).is_empty());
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
