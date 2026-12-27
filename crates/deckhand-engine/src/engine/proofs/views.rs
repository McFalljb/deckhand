//! The views, as each client gets them.

use deckhand_protocol::{caller::Caller, id::MachineId, plugin::PluginCapability, version::OrNew};

use super::*;

/// Each fills in what is its own, and the view moves with each of them. What the user is asked has ids of one kind, whoever
/// asks, and nobody can answer one of another.
#[test]
fn a_view_can_be_of_several_domains() {
    let mut desk = Desk::new();
    let (mut window, mut agent) = (desk.window(), desk.agent(1, Level::Balanced));
    let asks = |window: &Someone| window.views.views().confirmations.as_ref().unwrap().0.keys().copied().collect::<Vec<_>>();
    desk.does(|cx| {
        let ask: AskId = cx.new_id();
        cx.model[Probe].set("question", &ask.to_string());
        cx.model[Probe].set("lost", "x");
    });
    desk.hears(&mut window);
    let [its] = asks(&window)[..] else { panic!() };
    desk.runs(&mut agent, "set a 1");
    desk.hears(&mut window);
    assert!(asks(&window).len() == 2 && asks(&window).contains(&its));
    desk.asks(&mut window, ConfirmCancel { ask: its });
    assert_eq!((desk.answer(&mut window), asks(&window).len()), (Refused(ErrorCode::AlreadyAnswered), 2));
    desk.does(|cx| cx.model[Probe].unset("question"));
    desk.hears(&mut window);
    assert!(asks(&window).len() == 1 && !asks(&window).contains(&its));
}

/// Only the program that starts a core knows that a newer one didn't work here, and the window has it from the core.
#[test]
fn the_version_that_didnt_work_here_is_in_the_status() {
    for failed in [None, Some(Line::cleaned("2.0.0"))] {
        let mut desk = Desk::of(Setup { failed_version: failed.clone(), ..setup() }, &CAST);
        let window = desk.window();
        let update = serde_json::json!({ "state": "up_to_date", "checks": true, "later": false, "signed": true });
        let mut status = serde_json::from_value(serde_json::json!({ "version": "1.0.0", "holder": "connected", "update": update, "offers": [] })).unwrap();
        in_status(&See { model: &desk.core.model, who: &window.welcome.caller, client: None }, &mut status);
        assert_eq!(status.failed_version, failed);
    }
}

/// Like the files, while no checkout is chosen. Nobody subscribes anew for it.
#[test]
fn a_view_that_wasnt_there_and_now_is_comes_whole() {
    let mut desk = Desk::new();
    let (window, agent) = (desk.window(), desk.agent(1, Level::Free));
    let mut all = [window, agent];
    desk.does(|cx| cx.model[Probe].set("recoverable", "no"));
    // (who sees what is looked at again for the agent, when its rights change)
    for rights_too in [false, true] {
        desk.does(|cx| probe::may(cx, 1, Level::Free, Some(Reach::AllLocal)));
        all.iter_mut().for_each(|client| desk.watch(client, &[ViewName::Recoverable, ViewName::Notifications]));
        for (is_there, bells) in [("yes", 1), ("yes", 2), ("no", 3), ("yes", 4), ("no", 5)] {
            desk.does(|cx| {
                cx.model[Probe].set("recoverable", is_there);
                probe::rings(cx, "x");
                if rights_too {
                    probe::may(cx, 1, Level::Free, Some([Reach::AllLocal, Reach::PairedMachines][bells as usize % 2]));
                }
            });
            for client in &mut all {
                assert_eq!(desk.hears(client), []);
                // (an agent is never shown this one)
                let is_shown = is_there == "yes" && client.welcome.caller.is_user();
                assert_eq!((client.views.views().recoverable.is_some(), unread(client)), (is_shown, bells + if rights_too { 5 } else { 0 }), "{:?}", client.welcome.caller);
            }
        }
    }
}

#[test]
fn a_slow_reader_gets_one_whole_view_and_every_answer() {
    let mut desk = Desk::new();
    let (mut window, mut other) = (desk.window(), desk.another_user());
    desk.does(|cx| (0..200).for_each(|n| probe::rings(cx, &format!("{n} {}", "x".repeat(400)))));
    let (mut said, mut sent) = (0, 0);
    while sent < 2 * crate::limits::OUTBOX_VIEW_BYTES_MAX {
        said += 1;
        desk.runs(&mut window, &format!("bell {said}"));
        desk.hears(&mut other);
        // (of a longer text the bell keeps the first 200 bytes)
        sent += 200 * 200;
    }
    assert!(desk.core.shown[&window.link].waits() && !desk.core.shown[&other.link].waits());
    // It asks for them again while it has no room.
    let trail = desk.there.0.borrow().trail.len();
    desk.subscribes(&window, &[ViewName::Notifications]);
    assert_eq!(desk.there.0.borrow().trail.len(), trail);
    window.has_views = false;
    assert_eq!(desk.heard(&mut window), vec![Done; said]);
    assert_eq!((newest(&window), &window.views.views().notifications), (said, &other.views.views().notifications));
}

/// However slow the window is. Else a click could come to a page that has changed since.
#[test]
fn what_a_window_is_asked_for_comes_with_the_view_of_that_moment() {
    let mut desk = Desk::new();
    let (mut window, mut agent) = (desk.window(), desk.agent(1, Level::Free));
    let posted = std::cell::Cell::new(0);
    let one_more = |desk: &mut Desk| {
        posted.set(posted.get() + 1);
        desk.does(|cx| probe::rings(cx, &format!("{} {}", posted.get(), "x".repeat(900))));
    };
    for calls in [1, 2] {
        // (it has no room any more, and asked the core for a view)
        while !desk.core.shown[&window.link].waits() {
            one_more(&mut desk);
        }
        let mut then = vec![];
        for _ in 0..calls {
            one_more(&mut desk);
            desk.runs(&mut agent, "copy x");
            one_more(&mut desk);
        }
        for _ in 0..calls {
            desk.hears_until(&mut window, |it| matches!(it, CoreMessage::Call(_)));
            then.push(newest(&window));
        }
        desk.hears(&mut window);
        let now = newest(&window);
        assert_eq!((now, then), (posted.get(), (0..calls).map(|n| now - 2 * (calls - n) + 1).collect()));
    }
}

#[test]
fn whoever_reads_nothing_at_all_is_dropped_and_can_come_back() {
    let mut desk = Desk::new();
    let mut window = desk.window();
    desk.watch(&mut window, &[]);
    let text = "x".repeat(200 << 10);
    let mut asked = 0;
    while !desk.there.0.borrow().dropped.contains(&window.link) {
        desk.does(|cx| {
            cx.send(
                window.link,
                CoreMessage::Call(Call {
                    call: 1.into(),
                    what: deckhand_protocol::message::CallWhat::CopyText(deckhand_protocol::message::CopyText { text: deckhand_protocol::text::Text::new(&*text).unwrap() }),
                }),
            )
        });
        asked += 1;
        assert!(asked < 200);
    }
    let last = desk.runs(&mut window, "set a 1");
    desk.leaves(&window);
    desk.comes_back(&mut window);
    assert_eq!((desk.heard(&mut window).pop(), outcome(&mut desk, &mut window, last)), (Some(Done), "done"));
}

#[test]
fn only_what_moved_is_built_again() {
    let mut desk = Desk::new();
    let mut window = desk.window();
    let mut built = |desk: &mut Desk, what: &dyn Fn(&mut Cx<'_>)| {
        desk.core.shown.get_mut(&window.link).unwrap().built.clear();
        desk.does(what);
        desk.hears(&mut window);
        desk.core.shown[&window.link].built.clone()
    };
    let tab = |cx: &mut Cx<'_>| cx.model[Probe].show(ViewName::Tabs, Some(deckhand_protocol::view::Views::default()));
    let bell = |cx: &mut Cx<'_>| probe::rings(cx, "x");
    assert_eq!(built(&mut desk, &tab), [], "nobody looks at tabs here");
    assert_eq!(built(&mut desk, &bell), [ViewName::Notifications]);
    // (a domain that only fills something in counts as well)
    assert_eq!(built(&mut desk, &|cx| cx.model[Probe].set("a", "1")), [ViewName::Confirmations]);

    // It is sent once for each time that it moved, and not when nothing did.
    let mut agent = desk.agent(1, Level::Free);
    let sent = |desk: &Desk| desk.there.0.borrow().trail.iter().filter(|it| **it == format!("view.delta {}", window.link.0)).count();
    for (script, moves) in [("bell x", 1), ("set a 1", 0), ("bell y; refuse no", 0), ("look x", 0), ("bell y", 1)] {
        let before = sent(&desk);
        desk.runs(&mut agent, script);
        assert_eq!(sent(&desk) - before, moves, "{script}");
    }
}

fn own(client: &Someone) -> (Option<&Caller>, Option<&[OrNew<CommandName>]>) {
    let views = client.views.views();
    (views.client.as_ref().map(|it| &it.caller), views.actions.as_ref().map(|it| &*it.can))
}

/// Also those who see nothing else, like an agent that may only look at its own work. (What `Welcome` says is held in `promises`.)
#[test]
fn each_caller_sees_who_they_are_and_what_they_may_do() {
    let mut desk = Desk::new();
    let plugin = |name: &str| Caller::Plugin { plugin: name.parse().unwrap() };
    let Caller::Agent { agent, role } = for_agent(1).caller else { panic!() };
    let all = [
        (desk.window(), Caller::UserHere {}),
        (desk.browser(), Caller::UserInBrowser { device: "dev_a1".parse().unwrap() }),
        (desk.pairs(a_machine()).unwrap(), Caller::UserElsewhere { machine: MachineId([7; 8]) }),
        (desk.agent(1, Level::Strict), Caller::Agent { agent, role }),
        (desk.program(for_script()), Caller::Script {}),
        (desk.plugin("reads", &[PluginCapability::ReadState]), plugin("reads")),
        (desk.plugin("has-nothing", &[]), plugin("has-nothing")),
    ];
    for (mut client, who) in all {
        desk.watch(&mut client, &[ViewName::Client, ViewName::Actions, ViewName::Agents]);
        assert_eq!(own(&client), (Some(&who), Some(&*client.welcome.commands)));
        let sees_more = !matches!(client.welcome.caller, Caller::Agent { .. }) && client.welcome.caller != plugin("has-nothing");
        assert_eq!(client.views.views().agents.is_some(), sees_more, "{:?}", client.welcome.caller);
    }
}

/// Whoever has an agent's tools hears of it when others are to be on, and needs no new hello.
#[test]
fn what_an_agent_may_do_moves_with_its_rights() {
    let mut desk = Desk::new();
    let mut agent = desk.agent(1, Level::Strict);
    let mut window = desk.window();
    [&mut agent, &mut window].into_iter().for_each(|client| desk.watch(client, &[ViewName::Actions]));
    let sent = |desk: &Desk, to: LinkId| desk.there.0.borrow().trail.iter().filter(|it| it.starts_with("view.") && it.ends_with(&format!(" {}", to.0))).count();
    let users = sent(&desk, window.link);
    let has = |agent: &Someone| own(agent).1.unwrap().contains(&OrNew::Known(CommandName::MemoryNote));
    assert!(!has(&agent));
    for (level, may_note, moves) in [(Level::Free, true, 1), (Level::Free, true, 0), (Level::Strict, false, 1)] {
        let before = sent(&desk, agent.link);
        desk.does(|cx| probe::may(cx, 1, level, None));
        assert_eq!(desk.hears(&mut agent), []);
        assert_eq!((has(&agent), sent(&desk, agent.link) - before), (may_note, moves), "{level:?}");
        // The hello says the same.
        let again = desk.program(for_agent(1));
        assert_eq!(own(&agent).1, Some(&*again.welcome.commands), "{level:?}");
    }
    assert_eq!(sent(&desk, window.link), users, "for the user nothing has changed");
}

/// Another package's tests can turn `testing` on for a core that has no scripts.
#[test]
fn a_core_without_scripts_stands_in_for_nobody() {
    static BARE: Domains = Domains { parts: &[], ..*CAST.domains };
    assert!(!probe::stands_in(&Model::new(&BARE)));
}
