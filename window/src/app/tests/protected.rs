//! The user, the panel and the core on opposite ends of the actual window link.

use super::*;
use deckhand_protocol::id::AskId;

#[test]
fn a_sign_in_and_a_plugin_prompt_survive_a_cut_and_end_only_once() {
    let mut desk = Desk::new(json!([]));
    let token = "e".repeat(32);
    desk.views(json!({"confirmations":{
        "ask_1":{"ask":"ask_1","at":1,"by":{"kind":"script"},"asked":{"kind":"confirm","command":"agent.account.add","summary":"Sign in?","token":token,"may_cancel":true}},
        "ask_2":{"ask":"ask_2","at":2,"by":{"kind":"plugin","plugin":"tidy"},"asked":{"kind":"plugin","plugin":"tidy","question":"One?","wants":"confirm"}}
    }}));
    let first = Some(PromptKey::Confirmation(AskId::here(1)));
    assert_eq!(prompt(&desk.cx, &desk.view), first);
    desk.core.is_cut(&mut desk.cx);
    assert_eq!(prompt(&desk.cx, &desk.view), None);
    desk.core.welcomes(1, &desk.shown);
    assert!(desk.settle().is_empty());
    assert_eq!(prompt(&desk.cx, &desk.view), first);
    answer(&mut desk.cx, desk.handle, &desk.view, Choice::Approve);
    let sent = desk.hears().into_iter().find(|m| m["type"] == "command").unwrap();
    assert_eq!(sent["command"], json!({"type":"confirm.accept","ask":"ask_1","token":token}));
    let next = Some(PromptKey::ModPrompt(AskId::here(2)));
    assert_eq!(prompt(&desk.cx, &desk.view), next);
    desk.core.shows(&desk.shown);
    desk.hears();
    assert_eq!(prompt(&desk.cx, &desk.view), next);
    // The link is cut with the answer in flight. It is not sent again. Only the still-open question comes back.
    desk.core.is_cut(&mut desk.cx);
    desk.core.welcomes(1, &desk.shown);
    let outcome = desk.hears().into_iter().find(|m| m["type"] == "command").unwrap();
    assert_eq!(outcome["command"], json!({"type":"request.outcome","request":sent["id"]}));
    desk.core.ends(&outcome, json!({"end":"ok","reply":{"state":"unknown"}}));
    assert!(desk.settle().is_empty());
    assert_eq!(prompt(&desk.cx, &desk.view), first);
    desk.shown["confirmations"].as_object_mut().unwrap().remove("ask_1");
    desk.core.shows(&desk.shown);
    desk.settle();
    assert_eq!(prompt(&desk.cx, &desk.view), next);
    answer(&mut desk.cx, desk.handle, &desk.view, Choice::Approve);
    assert_eq!(desk.settle(), [json!({"type":"plugin.prompt_reply","prompt":"ask_2","accepted":true})]);
    desk.core.shows(&desk.shown);
    assert!(desk.settle().is_empty());
    assert_eq!(prompt(&desk.cx, &desk.view), None);
}

#[test]
fn a_panel_may_request_review_but_cannot_choose_the_package_or_approve_it() {
    let mut desk = Desk::drawn(json!([]), &asking(json!({"type":"review_mod","id":"tidy","package":"a".repeat(64),"accepted":true})));
    let row = json!({"about":{"plugin":"tidy","name":"Tidy","version":"2","state":"disabled","package":"a".repeat(64),"approved":"b".repeat(64),"capabilities":["display"],"errors":0},
       "shown":{"bars":[],"styles":[],"actions":[]},"data":{}});
    desk.views(json!({"plugins":{"tidy":row}}));
    assert_eq!(prompt(&desk.cx, &desk.view), None);
    click(&mut desk.cx, desk.handle, middle());
    assert!(desk.settle().is_empty());
    assert_eq!(prompt(&desk.cx, &desk.view), Some(PromptKey::ModReview("tidy".into())));
    answer(&mut desk.cx, desk.handle, &desk.view, Choice::Cancel);
    assert!(desk.settle().is_empty());
    click(&mut desk.cx, desk.handle, middle());
    assert!(desk.settle().is_empty());
    assert_eq!(prompt(&desk.cx, &desk.view), Some(PromptKey::ModReview("tidy".into())));
    answer(&mut desk.cx, desk.handle, &desk.view, Choice::Approve);
    assert_eq!(desk.settle(), [json!({"type":"plugin.approve","plugin":"tidy","package":"b".repeat(64)})]);
}

#[test]
fn a_notification_waits_for_the_views_and_never_leaves_a_draft() {
    let mut desk = Desk::new(json!([]));
    let agent = json!({"agent":"agt_1","run":1,"harness":"pi","role":"tab_agent","activity":{"state":"working"},"placement":"host","confinement":"none","session":"ses_1","tab":"tab_7","conversation":"conv_first"});
    let tab = tab("tab_7", json!({"kind":"agent","agent":"agt_1","action_items":[{"asked":{"item":"q|1","question":"Which?"},"state":{"state":"open"},"rev":2,"free_text":true}]}));
    desk.views(json!({"tabs":{"tab_7":tab},"agents":{"agt_1":agent}}));
    let notice = json!({"kind":"waiting","title":"Waiting","body":"Which?","shown":true,"in_front":true,"sound":"none","session":"ses_1","tab":"tab_7","agent":"agt_1","item":"q|1","rev":2});
    desk.core.says(json!({"type":"call","call":1900,"what":of(notice.clone(),json!({"do":"notify"}))}));
    let result = desk.hears().into_iter().find(|m| m["call"] == 1900).unwrap();
    assert_eq!(result["answer"]["end"], "ok");
    assert_eq!(desk.did("notify"), ["notify (front) Waiting - Which?"]);
    desk.core.says(json!({"type":"call","call":1901,"what":of(notice.clone(),json!({"do":"notify","sound":"tink","shown":false}))}));
    let result = desk.hears().into_iter().find(|m| m["call"] == 1901).unwrap();
    assert_eq!(result["answer"]["end"], "ok");
    assert_eq!(desk.did(""), ["sound Tink"]);
    let about = desk.cx.read_entity(&desk.view, |v, cx| {
        let shell = v.shell.read(cx);
        os::About::new(shell.shown().core().unwrap(), shell.views(), &serde_json::from_value(notice).unwrap())
    });
    let respond = |desk: &mut Desk, text: Option<&str>| {
        let response = SystemNotificationResponse { tag: about.tag(7), action_id: text.map(|t| SystemNotificationResponse::with_text("reply", t)) };
        desk.cx.update(|cx| desk.view.update(cx, |app, cx| app.notice_answered(&response, cx)));
    };
    desk.cx.update(|cx| desk.view.update(cx, |app, cx| app.set_ui("job_form", "unsaved".into(), cx)));
    respond(&mut desk, None);
    assert!(desk.settle().is_empty());
    assert_eq!(desk.ui("job_form"), "unsaved");
    let before = desk.toasts();
    respond(&mut desk, Some(&"ä".repeat(2049)));
    assert!(desk.settle().is_empty());
    assert!(desk.toasts() > before);
    desk.core.is_cut(&mut desk.cx);
    respond(&mut desk, Some("   "));
    respond(&mut desk, Some("  Here!  "));
    assert_eq!(desk.cx.read_entity(&desk.view, |app, _| app.notices.len()), 1);
    desk.core.welcomes(1, &desk.shown);
    let sent = desk.hears().into_iter().find(|m| m["type"] == "command").unwrap();
    assert_eq!(sent["command"], json!({"type":"action_item.answer","agent":"agt_1","item":"q|1","rev":2,"text":"  Here!  "}));
    let before = desk.toasts();
    desk.core.ends(&sent, json!({"end":"refused","refusal":{"code":"not_now","message":"Already answered"}}));
    desk.settle();
    assert!(desk.toasts() > before, "the reply is offered back");
    assert_eq!(desk.ui("job_form"), "unsaved");
    desk.cx.update(|cx| desk.view.update(cx, |app, cx| app.set_ui("job_form", Value::Null, cx)));
    respond(&mut desk, None);
    assert_eq!(desk.settle().iter().map(|c| c["type"].clone()).collect::<Vec<_>>(), ["session.focus", "tab.focus", "notice.mark_read"]);
    for state in ["working", "idle"] {
        desk.shown["agents"]["agt_1"]["activity"]["state"] = state.into();
        desk.core.shows(&desk.shown);
        desk.settle();
        respond(&mut desk, Some("Here"));
        let sent = desk.hears().into_iter().find(|m| m["type"] == "command").unwrap();
        let before = desk.toasts();
        desk.core.ends(&sent, json!({"end":"ok","reply":{}}));
        desk.settle();
        assert!(desk.toasts() > before, "{state}: success is said");
    }
    desk.core.is_cut(&mut desk.cx);
    respond(&mut desk, Some("Not for another store"));
    desk.core.welcomes(2, &desk.shown);
    assert!(desk.settle().is_empty());

    // Clicking a notification whose session has closed shows a toast and sends no session.focus.
    let closed_about = desk.cx.read_entity(&desk.view, |v, cx| {
        let shell = v.shell.read(cx);
        let notice = json!({"kind":"waiting","title":"Waiting","body":"Which?","shown":true,"in_front":true,"sound":"none","session":"ses_1","tab":"tab_7"});
        os::About::new(shell.shown().core().unwrap(), shell.views(), &serde_json::from_value(notice).unwrap())
    });
    desk.views(json!({"sessions":{},"tabs":{},"agents":{}}));
    let before = desk.toasts();
    let response = SystemNotificationResponse { tag: closed_about.tag(8), action_id: None };
    desk.cx.update(|cx| desk.view.update(cx, |app, cx| app.notice_answered(&response, cx)));
    assert!(desk.settle().is_empty());
    assert!(desk.toasts() > before, "closed session says so");

    // Clicking a job notification closes overlay pages before switching to AllJobs.
    let job_about = desk.cx.read_entity(&desk.view, |v, cx| {
        let shell = v.shell.read(cx);
        let notice = json!({"kind":"job","title":"Job","body":"Done","shown":true,"in_front":false,"sound":"none","job":"job_1"});
        os::About::new(shell.shown().core().unwrap(), shell.views(), &serde_json::from_value(notice).unwrap())
    });
    desk.cx.update(|cx| desk.view.update(cx, |app, cx| app.set_ui("settings_open", true.into(), cx)));
    let response = SystemNotificationResponse { tag: job_about.tag(9), action_id: None };
    desk.cx.update(|cx| desk.view.update(cx, |app, cx| app.notice_answered(&response, cx)));
    assert_eq!(desk.settle().iter().map(|c| c["type"].clone()).collect::<Vec<_>>(), ["view.left_tab"]);
    assert_eq!(desk.ui("settings_open"), false);
}

#[test]
fn a_plugin_gets_what_was_typed_before_a_cut_only_for_the_same_question() {
    let mut desk = Desk::new(json!([]));
    let mut p = json!({"ask":"ask_1","at":1,"by":{"kind":"plugin","plugin":"tidy"},"asked":{"kind":"plugin","plugin":"tidy","question":"Which?","wants":"text"}});
    for same in [true, false] {
        desk.views(json!({"confirmations":{"ask_1":p}}));
        desk.cx.advance_clock(crate::protected::ARM_DELAY);
        desk.press("x->x");
        desk.core.is_cut(&mut desk.cx);
        if !same {
            p["asked"]["question"] = "Where?".into();
            desk.shown["confirmations"]["ask_1"] = p.clone();
        }
        desk.core.welcomes(1, &desk.shown);
        assert!(desk.settle().is_empty());
        answer(&mut desk.cx, desk.handle, &desk.view, Choice::Approve);
        assert_eq!(desk.settle(), [json!({"type":"plugin.prompt_reply","prompt":"ask_1","accepted":true,"value":if same {"x"} else {""}})]);
        desk.views(json!({"confirmations":{}}));
    }
    // A local Quit prompt sitting in front across reconnect preserves the paused plugin draft until Quit is dismissed.
    let p = json!({"ask":"ask_2","at":2,"by":{"kind":"plugin","plugin":"tidy"},"asked":{"kind":"plugin","plugin":"tidy","question":"Which?","wants":"text"}});
    desk.views(json!({"confirmations":{"ask_2":p}}));
    desk.cx.advance_clock(crate::protected::ARM_DELAY);
    desk.press("z->z");
    desk.core.is_cut(&mut desk.cx);
    let protected = layer(&desk.cx, &desk.view);
    let _ = desk.handle.update(&mut desk.cx, |_, window, cx| {
        protected.update(cx, |l, cx| l.open(Prompt::Quit(crate::protected::QuitNotice::default()), window, cx));
    });
    let before = desk.toasts();
    desk.core.welcomes(1, &desk.shown);
    assert!(desk.settle().is_empty());
    assert_eq!(desk.toasts(), before, "paused reply is not falsely discarded behind Quit");
    answer(&mut desk.cx, desk.handle, &desk.view, Choice::Cancel);
    assert!(desk.settle().is_empty());
    answer(&mut desk.cx, desk.handle, &desk.view, Choice::Approve);
    assert_eq!(desk.settle(), [json!({"type":"plugin.prompt_reply","prompt":"ask_2","accepted":true,"value":"z"})]);
}

#[test]
fn uncorrelated_and_agent_confirmations_keep_their_true_origin() {
    use crate::protected::Origin as ShownOrigin;
    let mut desk = Desk::new(json!([]));
    let tok1 = "1".repeat(32);
    let tok2 = "2".repeat(32);
    let tok3 = "3".repeat(32);
    desk.views(json!({"confirmations":{
        "ask_1":{"ask":"ask_1","at":1,"by":{"kind":"user_here"},"asked":{"kind":"confirm","command":"file.trash","summary":"Trash A?","token":tok1,"may_cancel":true}},
        "ask_2":{"ask":"ask_2","at":2,"by":{"kind":"user_here"},"asked":{"kind":"confirm","command":"file.trash","summary":"Trash B?","token":tok2,"may_cancel":true}},
        "ask_3":{"ask":"ask_3","at":3,"by":{"kind":"agent","agent":"agt_1","role":"tab_agent"},"asked":{"kind":"confirm","command":"file.trash","summary":"Agent trash?","token":tok3,"may_cancel":true}}
    }}));
    let origin = |desk: &Desk| desk.cx.read_entity(&layer(&desk.cx, &desk.view), |l, _| l.current().map(|p| p.origin()));
    assert_eq!(origin(&desk), Some(ShownOrigin::Caller("This window (source unknown)".into())));
    // Sending an unrelated bundled command while ask_1 is open must not flip ask_1 to Bundled or drop Approve.
    desk.cx.update(|cx| {
        desk.view.update(cx, |app, cx| app.command(deckhand_protocol::command::desk::ViewFocus { widget: deckhand_protocol::text::Line::cleaned("") }, crate::app::asked::After::Nothing, cx))
    });
    let _ = desk.hears();
    assert_eq!(origin(&desk), Some(ShownOrigin::Caller("This window (source unknown)".into())));
    answer(&mut desk.cx, desk.handle, &desk.view, Choice::Approve);
    let cmds: Vec<_> = desk.hears().into_iter().filter(|m| m["type"] == "command").collect();
    assert!(cmds.iter().any(|m| m["command"] == json!({"type":"confirm.accept","ask":"ask_1","token":tok1})), "Approve must not be dropped while an unrelated command is in flight");
    // Removing ask_1 while confirm.accept is still in flight must not flip ask_2 to Bundled either.
    desk.shown["confirmations"].as_object_mut().unwrap().remove("ask_1");
    desk.core.shows(&desk.shown);
    desk.settle();
    assert_eq!(origin(&desk), Some(ShownOrigin::Caller("This window (source unknown)".into())));
    // Removing ask_2 exposes the agent's confirmation, which must never be shown as Bundled.
    desk.shown["confirmations"].as_object_mut().unwrap().remove("ask_2");
    desk.core.shows(&desk.shown);
    desk.settle();
    assert!(matches!(origin(&desk), Some(ShownOrigin::Caller(ref who)) if !who.is_empty()));
    assert_ne!(origin(&desk), Some(ShownOrigin::Bundled));
}

#[test]
fn offline_reset_survives_restart_and_syncs_only_on_the_live_epoch() {
    let mut desk = Desk::new(json!([]));
    let data = tempfile::tempdir().unwrap();
    let user = data.path().join("ui");
    fixture_view(&user, "mine", "work", "deckhand.setUi({ ran: true });", "div()");
    let source = user.join("panels/mine/main.js");
    let before = std::fs::read(&source).unwrap();
    let settings_at = |epoch| of(settings(json!([])), json!({"ui_look":{"theme":{"kind":"user","name":"mine"},"layout":{"kind":"auto"},"panels":{},"reset_epoch":epoch}}));
    let restart = |protected: bool| {
        let (mut cx, _, view) = open_with_data(defaults_with(|_| false).path(), Launch::None, Some(&user), WINDOW_MIN, Some(data.path().to_owned()));
        shows(&mut cx, &view, json!({"settings":settings_at(7)}));
        cx.read_entity(&view, |v, cx| assert_eq!(v.shell.read(cx).ui("ran").is_none(), protected));
        assert_eq!(std::fs::read(&source).unwrap(), before);
    };
    restart(false);
    desk.views(json!({"settings":settings_at(7)}));
    desk.cx.update(|cx| {
        desk.view.update(cx, |v, cx| {
            v.data_dir = Some(data.path().to_owned());
            v.set_ui("job_form", "new unsaved".into(), cx);
        })
    });
    desk.core.is_cut(&mut desk.cx);
    desk.cx
        .update_window(desk.handle, |_, w, cx| {
            let keystroke = Keystroke::parse("ctrl-alt-shift-escape").unwrap();
            w.dispatch_event(KeyDownEvent { keystroke, is_held: false, prefer_character_input: false }.to_platform_input(), cx);
        })
        .unwrap();
    draw(&mut desk.cx, desk.handle);
    assert_eq!(desk.ui("job_form"), "new unsaved");
    let marker = data.path().join("ui-reset.json");
    let saved = || serde_json::from_slice::<Value>(&std::fs::read(&marker).unwrap()).unwrap();
    assert_eq!(saved(), json!({"epoch":8,"pending":true}));
    drop(desk);
    // The replacement window has only the saved marker. Lose the request before any reply.
    let app = open_with_data(defaults_with(|_| false).path(), Launch::None, Some(&user), WINDOW_MIN, Some(data.path().to_owned()));
    let mut desk = Desk::from_window(json!([]), tempfile::tempdir().unwrap(), app);
    assert!(desk.ui("ran").is_null());
    assert!(desk.views(json!({"settings":settings_at(6)})).is_empty());
    desk.shown["settings"] = settings_at(7);
    desk.core.shows(&desk.shown);
    let commands = |desk: &mut Desk| desk.hears().into_iter().filter(|m| m["type"] == "command").collect::<Vec<_>>();
    let [sent]: [Value; 1] = commands(&mut desk).try_into().unwrap();
    assert_eq!(sent["command"], json!({"type":"ui.look.set","reset_epoch":7,"change":{"emergency_reset":true}}));
    desk.core.is_cut(&mut desk.cx);
    desk.core.welcomes(1, &desk.shown);
    let [outcome]: [Value; 1] = commands(&mut desk).try_into().unwrap();
    assert_eq!(outcome["command"], json!({"type":"request.outcome","request":sent["id"]}));
    desk.core.ends(&outcome, json!({"end":"ok","reply":{"state":"not_run"}}));
    assert_eq!(commands(&mut desk), std::slice::from_ref(&sent));
    // Uninstall advances the epoch during the retry. Retry on the current epoch without
    // reporting an error or acknowledging the reset on the strength of that advance alone.
    let before_toasts = desk.toasts();
    desk.shown["settings"] = settings_at(8);
    desk.core.shows(&desk.shown);
    assert!(commands(&mut desk).is_empty());
    desk.core.ends(&sent, json!({"end":"refused","refusal":{"code":"stale","message":"Changed"}}));
    assert_eq!(desk.settle(), [json!({"type":"ui.look.set","reset_epoch":8,"change":{"emergency_reset":true}})]);
    assert_eq!(desk.toasts(), before_toasts);
    assert_eq!(saved(), json!({"epoch":9,"pending":true}));
    let mut cleared = settings_at(9);
    cleared["ui_look"] = json!({"theme":{"kind":"shipped"},"layout":{"kind":"shipped"},"panels":{"status_bar":{"kind":"shipped"}},"reset_epoch":9});
    assert!(desk.views(json!({"settings":cleared})).is_empty());
    assert_eq!(saved(), json!({"epoch":9,"pending":false}));
    assert!(desk.views(json!({"settings":settings_at(7)})).is_empty());
    restart(true);
    std::fs::write(&marker, "{").unwrap();
    restart(true);
    std::fs::remove_file(&marker).unwrap();
    std::os::unix::fs::symlink(&source, &marker).unwrap();
    restart(true);
}

#[test]
fn a_failed_reset_write_does_not_delay_fallback_or_lose_the_retry() {
    let mut desk = Desk::new(json!([]));
    let data = tempfile::tempdir().unwrap();
    let file = data.path().join("personal");
    let marker = data.path().join("ui-reset.json");
    std::fs::write(&file, "keep").unwrap();
    std::os::unix::fs::symlink(&file, &marker).unwrap();
    desk.cx.update(|cx| desk.view.update(cx, |v, _| v.data_dir = Some(data.path().to_owned())));
    let look = of(settings(json!([])), json!({"ui_look":{"theme":{"kind":"shipped"},"layout":{"kind":"auto"},"panels":{},"reset_epoch":3}}));
    desk.views(json!({"settings":look}));
    let before = desk.toasts();
    let request = json!({"type":"ui.look.set","reset_epoch":3,"change":{"emergency_reset":true}});
    assert_eq!(desk.press("ctrl-alt-shift-escape"), std::slice::from_ref(&request));
    assert!(desk.toasts() > before);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "keep");
    desk.cx.read_entity(&desk.view, |app, cx| assert!(app.shell.read(cx).state()["panels"].get("panes").is_none()));
    std::fs::remove_file(&marker).unwrap();
    desk.core.is_cut(&mut desk.cx);
    desk.core.welcomes(1, &desk.shown);
    assert_eq!(desk.settle(), [request]);
    assert_eq!(serde_json::from_slice::<Value>(&std::fs::read(marker).unwrap()).unwrap(), json!({"epoch":4,"pending":true}));
}

#[test]
fn a_full_queue_retries_reset_when_a_request_ends() {
    let mut desk = Desk::new(json!([]));
    let data = tempfile::tempdir().unwrap();
    let look = of(settings(json!([])), json!({"ui_look":{"theme":{"kind":"shipped"},"layout":{"kind":"auto"},"panels":{},"reset_epoch":4}}));
    desk.views(json!({"settings":look}));
    let before = desk.toasts();
    desk.cx.update(|cx| {
        desk.view.update(cx, |app, cx| {
            app.data_dir = Some(data.path().to_owned());
            for _ in 0..64 {
                app.command(ViewFocus { widget: Line::cleaned("settings") }, After::Nothing, cx);
            }
            app.run_menu(MenuCommand::EmergencyReset, cx);
        })
    });
    let sent = desk.hears().into_iter().filter(|m| m["type"] == "command").collect::<Vec<_>>();
    assert_eq!(sent.len(), 64);
    assert!(sent.iter().all(|m| m["command"]["type"] == "view.focus"));
    desk.core.ends(&sent[0], json!({"end":"ok","reply":{}}));
    assert_eq!(desk.settle(), [json!({"type":"ui.look.set","reset_epoch":4,"change":{"emergency_reset":true}})]);
    assert_eq!(desk.toasts(), before);
}
