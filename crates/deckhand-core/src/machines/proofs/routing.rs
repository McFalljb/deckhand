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
fn an_unapproved_plugin_action_is_never_a_user_command() {
    use deckhand_protocol::{id::PluginId, plugin::PluginCall, text::Sha256};
    let mut c = connected();
    let mut plugin = PluginId::named("example").unwrap();
    plugin.machine = Some(c.id_b);
    let call = PluginCall { plugin, package: Sha256([1; 32]), action: line("show"), args: None, session: None };
    c.a.asks(&mut c.win_a, call);
    assert_eq!(c.a.answer(&mut c.win_a), Heard::Pending);
    let [ClientMessage::PluginCommand(it)] = &take(&mut c)[..] else { panic!() };
    assert!(it.call.plugin.machine.is_none());
    c.b.turn(Event::Said { link: c.b_link_for_a.unwrap(), bytes: write(&ClientMessage::PluginCommand(it.clone())) });
    c.pump_b_to_a();
    assert!(matches!(c.a.answer(&mut c.win_a),Heard::Finished(it) if matches!(*it,Heard::Refused(_))));
}
