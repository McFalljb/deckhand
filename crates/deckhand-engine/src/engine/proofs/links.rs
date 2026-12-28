//! Who is there.

use deckhand_protocol::{
    caller::AgentRole,
    hello::ClientRun,
    id::{ClientId, ProjectId},
    policy::{Control, PolicyChange, PolicyControl},
};
use serde_json::json;

use super::*;

#[test]
fn only_who_proves_it_gets_in() {
    use deckhand_protocol::hello::{Client as Kind, IntegrationHello, PluginHello, ProgramHello, WindowHello};
    let mut desk = Desk::new();
    let token = |caller, gets| Token { caller, gets, tab: None, session: None, good: always() };
    let agent = Caller::Agent { agent: "agt_1".parse().unwrap(), role: deckhand_protocol::caller::AgentRole::TabAgent };
    let plugin = Caller::Plugin { plugin: "notes".parse().unwrap() };
    let package = Sha256([5; 32]);
    let app = Caller::App { tab: "tab_1".parse().unwrap() };
    let mut secrets = vec![];
    desk.does(|cx| {
        secrets = vec![
            tokens::give(cx, token(agent.clone(), tokens::Gets::Nothing)),
            tokens::give(cx, token(plugin.clone(), tokens::Gets::Plugin { package, may: vec![] })),
            tokens::give(cx, token(app.clone(), tokens::Gets::Nothing)),
            tokens::give(cx, token(Caller::Script {}, tokens::Gets::Nothing)),
        ];
    });
    let [of_agent, of_plugin, of_app, of_script] = &secrets[..] else { panic!() };
    let integration = || deckhand_protocol::agent::Integration { harness: "pi".parse().unwrap(), version: Line::new("1").unwrap(), tools: vec![], abilities: vec![], failed: None };
    let window = |token: &str| Kind::Window(WindowHello { token: Secret::new(token) });
    let program = |token: &Secret| Kind::Program(ProgramHello { token: token.clone() });
    let here = |is_ours: bool| Peer::Program { line: vec![testing::program(9)], ours: testing::signed("1.0.0").filter(|_| is_ours) };
    let ((browser, a_key), (machine, a_name)) = (a_browser(), a_machine());
    use ErrorCode::*;
    for (peer, kind, want) in [
        (here(true), window(WINDOW), Ok(Caller::UserHere {})),
        (here(false), window(WINDOW), Err(NotDeckhand)),
        (here(true), window("another"), Err(UnknownToken)),
        (browser.clone(), window(WINDOW), Err(NotDeckhand)),
        (here(true), a_key.clone(), Err(NotDeckhand)),
        (here(true), a_name.clone(), Err(NotDeckhand)),
        (machine.clone(), a_key.clone(), Err(NotDeckhand)),
        (browser.clone(), a_key, Err(NotAccepting)),
        (machine.clone(), a_name, Err(NotAccepting)),
        (here(false), program(of_agent), Ok(agent.clone())),
        (here(false), program(of_script), Ok(Caller::Script {})),
        (here(false), program(of_app), Err(UnknownToken)),
        (here(false), program(&Secret::new("guess")), Err(UnknownToken)),
        (browser, program(of_script), Err(UnknownToken)),
        (machine, program(of_agent), Err(UnknownToken)),
        (here(false), Kind::Integration(IntegrationHello { token: of_agent.clone(), integration: integration() }), Ok(agent)),
        (here(false), Kind::Integration(IntegrationHello { token: of_script.clone(), integration: integration() }), Err(UnknownToken)),
        (here(false), Kind::Plugin(PluginHello { token: of_plugin.clone(), package }), Ok(plugin)),
        (here(false), Kind::Plugin(PluginHello { token: of_plugin.clone(), package: Sha256([6; 32]) }), Err(UnknownToken)),
    ] {
        let said = format!("{kind:?} of {peer:?}");
        assert_eq!(desk.opens(peer, kind).map(|it| it.welcome.caller).map_err(|refusal| refusal.code()), want, "{said}");
    }
    // Nobody finds a token in the store.
    let store = format!("{:?}", desk.there.0.borrow().store);
    assert!(secrets.iter().all(|secret| !store.contains(secret.reveal())) && !store.contains(WINDOW));
}

fn opens_a_window(desk: &mut Desk, pid: u32, started: u64) -> Result<Someone, ErrorCode> {
    let kind = deckhand_protocol::hello::Client::Window(deckhand_protocol::hello::WindowHello { token: Secret::new(WINDOW) });
    desk.there.0.borrow_mut().runs.insert(io::ProcessId { pid, started });
    desk.opens(Peer::Program { line: vec![io::ProcessId { pid, started }, program(1)], ours: signed("1.0.0") }, kind).map_err(|refusal| refusal.code())
}
/// It gets what was on its way, and then its last word. The view that it had no room for it gets no more.
#[test]
fn an_older_window_that_doesnt_read_is_told_to_close_too() {
    let mut desk = Desk::new();
    let mut older = opens_a_window(&mut desk, 50, 5).unwrap();
    desk.watch(&mut older, &[ViewName::Notifications]);
    while !desk.core.shown[&older.link].waits() {
        desk.does(|cx| probe::rings(cx, &"x".repeat(900)));
    }
    let mut newer = opens_a_window(&mut desk, 50, 6).unwrap();
    desk.watch(&mut newer, &[ViewName::Notifications]);
    let said = desk.hears(&mut older);
    assert!(matches!(said[..], [CoreMessage::Call(Call { what: deckhand_protocol::message::CallWhat::CloseWindow(_), .. }), CoreMessage::Refused(_)]), "{said:?}");
    assert!(unread(&newer) > 0 && !desk.there.0.borrow().dropped.contains(&newer.link));
}

/// The newer one wins, in whichever order they come. The older is told to close, and doesn't push it out again.
#[test]
fn there_is_one_window_and_it_is_the_newer_one() {
    let mut desk = Desk::new();
    let opens = opens_a_window;
    let mut older = opens(&mut desk, 50, 5).unwrap();
    let mut newer = opens(&mut desk, 40, 6).unwrap();
    let said = desk.hears(&mut older);
    let [CoreMessage::Call(Call { what: deckhand_protocol::message::CallWhat::CloseWindow(_), .. }), CoreMessage::Refused(_)] = said[..] else { panic!("{said:?}") };
    let dropped = |desk: &Desk, client: &Someone| desk.there.0.borrow().dropped.contains(&client.link);
    assert_eq!((dropped(&desk, &older), opens(&mut desk, 50, 5).err()), (true, Some(ErrorCode::AlreadyExists)));
    desk.leaves(&older);

    // One that only lost its link hears nothing of this, though the core hasn't seen the old link end.
    let mut lost = newer.clone();
    desk.runs(&mut newer, "set a 1");
    desk.comes_back(&mut newer);
    assert_eq!((desk.heard(&mut newer), desk.heard(&mut lost), dropped(&desk, &lost), dropped(&desk, &newer)), (vec![Done], vec![Done, Ended(ErrorCode::AlreadyExists)], true, false));
    // (the older one is the first at the next core)
    desk.restart(Ends::Killed);
    let mut older = opens(&mut desk, 50, 5).unwrap();
    desk.comes_back(&mut newer);
    assert!(matches!(desk.heard(&mut older)[..], [Called(_), Ended(ErrorCode::AlreadyExists)]) && !dropped(&desk, &newer));
    // Once the newer one has ended, the one that is left is the window.
    desk.there.0.borrow_mut().runs.remove(&io::ProcessId { pid: 40, started: 6 });
    assert!(opens(&mut desk, 50, 5).is_ok());
}

/// Which program it is and where it draws, its window says in any order and at any time: before the app comes, or after. The
/// answer is the app's own protocol's, its first line, and what the app said meanwhile isn't lost.
#[test]
fn an_app_is_let_in_once_its_window_has_said_which_it_is_and_where_it_draws() {
    #[derive(Debug, Clone, Copy, PartialEq)]
    enum It {
        Comes,
        IsKnown,
        HasADoor,
    }
    use It::*;
    for order in [[Comes, IsKnown, HasADoor], [Comes, HasADoor, IsKnown], [IsKnown, Comes, HasADoor], [HasADoor, Comes, IsKnown], [IsKnown, HasADoor, Comes], [HasADoor, IsKnown, Comes]] {
        let mut desk = Desk::new();
        let token = desk.app_token(tokens::Good::Inside(vec![]));
        let link = LinkId(70);
        for (n, step) in order.into_iter().enumerate() {
            assert_eq!(desk.lines(link), [json!(null); 0], "{order:?}");
            match step {
                Comes => {
                    desk.app_says_hello(link, &token);
                    desk.turn(Event::Said { link, bytes: b"early 1".into() });
                    desk.turn(Event::Said { link, bytes: b"early 2".into() });
                }
                // (a wrapper, which starts the one that connects)
                IsKnown => desk.does(|cx| tokens::bind(cx, &tokens::hash(&token), program(200))),
                HasADoor => desk.does(|cx| cx.model[Probe].set("door tab_1", "frames.1")),
            }
            let is_in = desk.model().engine.links().any(|(id, _)| *id == link);
            assert_eq!((is_in, desk.app_said().is_some()), (n == 2, n == 2), "{order:?}");
        }
        desk.turn(Event::Said { link, bytes: b"late".into() });
        let [welcome] = &desk.lines(link)[..] else { panic!("{order:?}") };
        let data = &welcome["result"]["data"];
        assert_eq!((&welcome["id"], &welcome["v"], &data["tab_id"], &data["frames"]["service"], &data["display"]["fps"]), (&json!("h"), &json!(1), &json!(1), &json!("frames.1"), &json!(120)));
        assert_eq!(data["reconnect_token"], token.reveal());
        assert_eq!(desk.app_said().unwrap(), "tab_1: early 1\ntab_1: early 2\ntab_1: late\n", "{order:?}");
        // It comes back with the token that it has, and hears of its end in the same way.
        let again = LinkId(71);
        desk.turn(Event::Closed { link, by_them: false });
        desk.app_says_hello(again, &token);
        assert_eq!(desk.lines(again).len(), 1);
        desk.does(|cx| tokens::revoke(cx, |caller| matches!(caller, Caller::App { .. })));
        let [end] = &desk.lines(again)[..] else { panic!("{order:?}") };
        assert_eq!((&end["id"], &end["result"]["ok"], &end["result"]["code"]), (&json!(""), &json!(false), &json!("unknown_token")));
        assert!(desk.there.0.borrow().dropped.contains(&again));
    }
}

/// Each in the app's own form, by the id of its hello, and nothing that it said is heard.
#[test]
fn an_app_that_isnt_let_in_hears_why() {
    let hello = |token: &Secret, v: u8| json!({ "id": "h", "v": v, "type": "hello", "token": token }).to_string();
    let here = |pid| Peer::Program { line: vec![program(pid)], ours: signed("1.0.0") };
    let mut desk = Desk::new();
    let ours = desk.app_token(tokens::Good::Inside(vec![program(200)]));
    let ended = desk.app_token(tokens::Good::While(vec![program(201)]));
    let mut agents = None;
    desk.does(|cx| agents = Some(tokens::give(cx, Token { caller: Caller::Script {}, gets: tokens::Gets::Nothing, tab: None, session: None, good: always() })));
    desk.does(|cx| cx.model[Probe].set("door tab_1", "frames.1"));
    desk.there.0.borrow_mut().runs.remove(&program(201));
    for (n, (peer, line, why)) in (80..).zip([
        (here(200), hello(&Secret::new("guess"), 1), "unknown_token"),
        (here(200), hello(&agents.unwrap(), 1), "unknown_token"),
        (here(200), hello(&ended, 1), "unknown_token"),
        (here(202), hello(&ours, 1), "unknown_token"),
        (a_browser().0, hello(&ours, 1), "unknown_token"),
        (a_machine().0, hello(&ours, 1), "unknown_token"),
        (here(200), hello(&ours, 2), "core_outdated"),
        (here(200), r#"{"id":"h","v":1,"type":"hello"}"#.into(), "bad_message"),
    ]) {
        let link = LinkId(n);
        desk.turn(Event::Opened { link, peer });
        desk.turn(Event::Said { link, bytes: line.into() });
        desk.turn(Event::Said { link, bytes: b"more".into() });
        let [refused] = &desk.lines(link)[..] else { panic!("{n}") };
        assert_eq!((&refused["id"], &refused["type"], &refused["result"]["ok"], &refused["result"]["code"]), (&json!("h"), &json!("result"), &json!(false), &json!(why)), "{n}");
        assert!(desk.there.0.borrow().dropped.contains(&link) && desk.app_said().is_none(), "{n}");
    }
    // Its window doesn't say it in time.
    desk.does(|cx| cx.model[Probe].unset("door tab_1"));
    let link = LinkId(90);
    desk.app_says_hello(link, &ours);
    desk.later(crate::limits::HELLO_WAIT - std::time::Duration::from_millis(1));
    assert!(!desk.there.0.borrow().dropped.contains(&link));
    desk.later(std::time::Duration::from_millis(1));
    let [late] = &desk.lines(link)[..] else { panic!() };
    assert_eq!((&late["id"], &late["result"]["code"]), (&json!("h"), &json!("timeout")));
    desk.does(|cx| cx.model[Probe].set("door tab_1", "frames.1"));
    assert_eq!(desk.lines(link), [json!(null); 0], "it has ended");
}

#[test]
pub fn an_app_that_says_too_much_before_it_is_let_in_is_refused() {
    use crate::limits::{APP_EARLY_BYTES_MAX, INBOX_MESSAGES_MAX};
    // Few large ones, and many small ones: each is a unit of the turn that lets it in.
    for (line, fit) in [(vec![b'x'; APP_EARLY_BYTES_MAX / 4], 4), (vec![], INBOX_MESSAGES_MAX)] {
        let mut desk = Desk::new();
        let token = desk.app_token(tokens::Good::Inside(vec![program(200)]));
        let link = LinkId(70);
        desk.app_says_hello(link, &token);
        for _ in 0..fit {
            desk.turn(Event::Said { link, bytes: line.clone() });
        }
        assert!(!desk.there.0.borrow().dropped.contains(&link), "{fit} fit");
        desk.turn(Event::Said { link, bytes: line });
        let [refused] = &desk.lines(link)[..] else { panic!("one more than {fit}") };
        assert_eq!((&refused["id"], &refused["result"]["code"]), (&json!("h"), &json!("queue_full")));
    }
}

/// What the window tells of its apps, and is told: nobody else may say it, or hears it.
#[test]
fn only_the_window_hosts_apps() {
    let mut desk = Desk::new();
    let tab: deckhand_protocol::id::TabId = "tab_1".parse().unwrap();
    let line = || deckhand_protocol::text::AppLine::new(r#"{"v":1}"#).unwrap();
    let says = [
        ClientMessage::AppStarts(deckhand_protocol::message::AppStarts { tab, attempt: Count::default() }),
        ClientMessage::AppLine(deckhand_protocol::message::ToApp { tab, attempt: Count::default(), line: line() }),
        ClientMessage::TabReport(serde_json::from_value(json!({ "what": { "kind": "app", "tab": tab, "attempt": 1, "state": "running" } })).unwrap()),
    ];
    let hears = [
        CoreMessage::AppEnv(deckhand_protocol::message::AppEnv { tab, attempt: Count::default(), env: [].into() }),
        CoreMessage::AppSaid(deckhand_protocol::message::FromApp { tab, line: line() }),
        CoreMessage::AppLink(deckhand_protocol::message::AppLink { tab, up: true, app: None }),
    ];
    let script = Token { caller: Caller::Script {}, gets: tokens::Gets::Nothing, tab: None, session: None, good: always() };
    let machine = |desk: &mut Desk| desk.pairs(a_machine()).unwrap();
    let who: [&dyn Fn(&mut Desk) -> Someone; 5] = [&|desk| desk.window(), &|desk| desk.browser(), &machine, &|desk| desk.agent(1, Level::Free), &|desk| desk.program(script.clone())];
    for (n, who) in who.into_iter().enumerate() {
        let is_window = n == 0;
        for said in &says {
            let mut them = who(&mut desk);
            let notes = desk.there.0.borrow().notes.len();
            desk.says(&them, said);
            let (noted, ended) = (desk.there.0.borrow().notes.len() > notes, desk.there.0.borrow().dropped.contains(&them.link));
            // (whoever starts an app waits for an answer, so they are told that none comes)
            let waits = matches!(said, ClientMessage::AppStarts(_));
            assert_eq!((noted, ended), if is_window { (false, false) } else { (!waits, waits) }, "{n}: {said:?}");
            if ended {
                assert_eq!(desk.heard(&mut them), [Ended(ErrorCode::BadMessage)]);
            }
        }
        let mut them = who(&mut desk);
        for message in &hears {
            _ = desk.core.unit(None, |cx| {
                cx.send(them.link, message.clone());
                Ok(Told::Later)
            });
        }
        assert_eq!(desk.hears(&mut them), if is_window { &hears[..] } else { &[] }, "{n}");
    }
}

/// Whose program it is takes the system a while to say, so whoever connected first can be heard of last. The link that was opened
/// last stays, in whichever order they come: of each run of a client, and of the window also if it is for another run.
#[test]
fn of_two_links_the_one_that_was_opened_last_stays() {
    let window = deckhand_protocol::hello::Client::Window(deckhand_protocol::hello::WindowHello { token: Secret::new(WINDOW) });
    let this = Peer::Program { line: vec![program(50), program(1)], ours: signed("1.0.0") };
    let run = |id| Some(ClientRun { id: ClientId(id), received: Count::default() });
    let (browser, key) = a_browser();
    for (peer, kind, runs) in [(&this, &window, [7, 7]), (&this, &window, [7, 8]), (&browser, &key, [7, 7])] {
        for order in [[11, 12], [12, 11]] {
            let mut desk = Desk::new();
            desk.browser(); // (it is known from here on)
            for n in order {
                desk.turn(Event::Opened { link: LinkId(n), peer: peer.clone() });
                desk.says_hello(LinkId(n), kind, run(runs[n as usize - 11]));
            }
            let is_ended = |n| desk.there.0.borrow().dropped.contains(&LinkId(n));
            assert_eq!([11, 12].map(is_ended), [true, false], "{kind:?} {runs:?} {order:?}");
            assert!(desk.model().engine.links.get(&LinkId(12)).is_some_and(|it| it.caller.is_some()));
            let last = desk.reads(LinkId(11)).pop();
            assert!(matches!(last, Some(CoreMessage::Refused(refused)) if refused.refusal.code() == ErrorCode::AlreadyExists));
        }
    }
}

/// It goes by the version in the window's signature, and is kept: also when the core has ended since.
#[test]
fn a_window_that_is_older_than_the_last_one_is_refused() {
    let mut desk = Desk::new();
    let mut pid = 40;
    let mut opens = |desk: &mut Desk, version: &str| {
        pid += 1;
        desk.there.0.borrow_mut().runs.clear();
        let window = |token: &str| deckhand_protocol::hello::Client::Window(deckhand_protocol::hello::WindowHello { token: Secret::new(token) });
        let peer = Peer::Program { line: vec![testing::program(pid)], ours: signed(version) };
        // (whoever isn't let in raises nothing)
        let newest = Peer::Program { line: vec![testing::program(pid)], ours: signed("9.9.9") };
        assert_eq!(desk.opens(newest, window("another")).err().map(|refusal| refusal.code()), Some(ErrorCode::UnknownToken));
        desk.opens(peer, window(WINDOW)).err().map(|refusal| refusal.code())
    };
    use ErrorCode::WindowTooOld;
    let mut says = |desk: &mut Desk, versions: [&str; 3]| versions.map(|version| opens(desk, version));
    assert_eq!(says(&mut desk, ["a build", "2.3.0", "2.3.0"]), [None, None, None]);
    let commits = desk.there.0.borrow().revision;
    assert_eq!(says(&mut desk, ["2.2.9", "a build", "2.3.0"]), [Some(WindowTooOld), Some(WindowTooOld), None]);
    assert_eq!(desk.there.0.borrow().revision, commits, "it is only written when it changes");
    desk.restart(Ends::Killed);
    assert_eq!(says(&mut desk, ["2.2.9", "2.10.0", "2.3.0"]), [Some(WindowTooOld), None, Some(WindowTooOld)]);
}

#[test]
pub fn before_its_hello_a_link_is_nobody() {
    let mut desk = Desk::new();
    let link = LinkId(1);
    desk.turn(Event::Opened { link, peer: a_browser().0 });
    let id = RequestId { epoch: StoreEpoch(1), client: 1, seq: 1.into() };
    desk.turn(Event::Said { link, bytes: write(&ClientMessage::Command(Request { id, command: a_script("set a 1") })) });
    assert!(desk.there.0.borrow().dropped.contains(&link) && row(&desk, "a").is_none());
    let silent = LinkId(2);
    desk.turn(Event::Opened { link: silent, peer: a_browser().0 });
    desk.later(crate::limits::HELLO_WAIT);
    assert!(desk.there.0.borrow().dropped.contains(&silent));
    desk.turn(Event::Closed { link: silent, by_them: false });
}

/// Also what they had sent before that isn't done any more.
#[test]
fn a_token_ends_with_its_program_and_so_does_its_link() {
    let mut desk = Desk::new();
    let caller = Caller::Script {};
    let give = |desk: &mut Desk, good| {
        let mut secret = None;
        desk.does(|cx| secret = Some(tokens::give(cx, Token { caller: caller.clone(), gets: tokens::Gets::Nothing, tab: None, session: None, good })));
        secret.unwrap()
    };
    let (of_running, of_inside) = (give(&mut desk, tokens::Good::While(vec![])), give(&mut desk, tokens::Good::Inside(vec![])));
    let opens = |desk: &mut Desk, token: &Secret, line: &[u32]| {
        let line = line.iter().map(|pid| program(*pid)).collect();
        desk.opens(Peer::Program { line, ours: None }, deckhand_protocol::hello::Client::Program(deckhand_protocol::hello::ProgramHello { token: token.clone() }))
    };
    assert!(opens(&mut desk, &of_running, &[7]).is_err(), "for nobody yet");
    desk.there.0.borrow_mut().runs.insert(program(7));
    for token in [&of_running, &of_inside] {
        desk.does(|cx| tokens::bind(cx, &tokens::hash(token), program(7)));
    }
    assert!(opens(&mut desk, &of_running, &[30]).is_ok() && opens(&mut desk, &of_inside, &[30]).is_err() && opens(&mut desk, &of_inside, &[31, 7, 1]).is_ok());

    let mut it = opens(&mut desk, &of_running, &[7]).unwrap();
    desk.restart(Ends::Killed);
    desk.comes_back(&mut it);
    desk.does(|cx| tokens::revoke(cx, |of| *of == Caller::Script {}));
    desk.runs(&mut it, "set a 1");
    assert!(desk.there.0.borrow().dropped.contains(&it.link) && row(&desk, "a").is_none());
    assert!(opens(&mut desk, &of_running, &[7]).is_err());

    // Whoever finds out that the program has ended: the token goes, with all its links. A program that runs and isn't the one is
    // refused, and nothing else.
    for good in [tokens::Good::While as fn(_) -> _, tokens::Good::Inside] {
        for found_by_another in [false, true] {
            desk.there.0.borrow_mut().runs.extend([program(8), program(9)]);
            let left = give(&mut desk, good(vec![program(8)]));
            let is_there = |desk: &Desk| tokens::get(desk.model(), &tokens::hash(&left)).is_some();
            let its_own = opens(&mut desk, &left, &[8]).unwrap();
            let is_dropped = |desk: &Desk| desk.there.0.borrow().dropped.contains(&its_own.link);
            let inside = matches!(good(vec![]), tokens::Good::Inside(_));
            assert_eq!(opens(&mut desk, &left, &[9]).is_err(), inside);
            assert_eq!((is_there(&desk), is_dropped(&desk)), (true, false), "that wasn't the one");
            desk.there.0.borrow_mut().runs.remove(&program(8));
            assert!(opens(&mut desk, &left, &[if found_by_another { 9 } else { 8 }]).is_err(), "its program has ended");
            assert_eq!((is_there(&desk), is_dropped(&desk)), (false, true), "and all that it had goes with it");
        }
    }
    // One that no program was ever told of waits for that.
    let unbound = give(&mut desk, tokens::Good::Inside(vec![]));
    assert!(opens(&mut desk, &unbound, &[9]).is_err() && tokens::get(desk.model(), &tokens::hash(&unbound)).is_some());
    desk.does(|cx| tokens::bind(cx, &tokens::hash(&unbound), program(9)));
    desk.there.0.borrow_mut().runs.clear();
    desk.restart(Ends::Killed);
    assert!(desk.core.model.engine.tokens.is_empty());
}

#[test]
fn a_change_of_rights_counts_at_once() {
    let mut desk = Desk::new();
    let mut agent = desk.agent(1, Level::Free);
    desk.runs(&mut agent, "look x; set a 1");
    let less = PolicyChange::Control(PolicyControl { role: AgentRole::TabAgent, control: Control::OwnWork });
    desk.does(|cx| probe::is_on(cx, deckhand_protocol::id::AgentId::here(1), ProjectId::here(1), Level::Free, vec![less]));
    desk.works("x");
    assert_eq!((desk.heard(&mut agent), row(&desk, "a")), (vec![Pending, finished(Refused(ErrorCode::NotPermitted))], None));
}

/// A client answers a call however late. The core that asked can have been killed since, and the next one has asked something
/// else: that isn't answered by it.
#[test]
fn an_answer_to_the_core_before_answers_nothing() {
    let mut desk = Desk::new();
    let mut window = desk.window();
    desk.runs(&mut window, "open https://a.example; set a 1");
    let [Called(old), Pending] = desk.heard(&mut window)[..] else { panic!() };
    desk.restart(Ends::Killed);
    desk.comes_back(&mut window);
    desk.runs(&mut window, "open https://b.example; set b 1");
    let [Called(new), Pending] = desk.heard(&mut window)[..] else { panic!() };
    desk.answers(&window, old, done());
    assert_eq!((desk.heard(&mut window), row(&desk, "b")), (vec![], None));
    desk.answers(&window, new, done());
    assert_eq!((desk.heard(&mut window), row(&desk, "b").as_deref()), (vec![finished(Done)], Some("1")));
}
/// Nor if an older store is put back and the clock is set back, so that the run has the number of the one before.
#[test]
fn nor_does_it_when_the_run_has_the_same_number() {
    let mut desk = Desk::new();
    let copy = desk.there.0.borrow().store.clone();
    desk.restart(Ends::Killed);
    let mut window = desk.window();
    desk.runs(&mut window, "open https://a.example; set a 1");
    let [Called(old), Pending] = desk.heard(&mut window)[..] else { panic!() };
    let run = desk.core.run();
    {
        let mut world = desk.there.0.borrow_mut();
        (world.copy, world.wall) = (Some(copy), world.wall - 1);
    }
    desk.restart(Ends::PutBack);
    assert_eq!(desk.core.run(), run, "else this shows nothing");
    let mut window = desk.window();
    desk.runs(&mut window, "open https://b.example; set b 1");
    let [Called(_), Pending] = desk.heard(&mut window)[..] else { panic!() };
    desk.answers(&window, old, done());
    assert_eq!((desk.heard(&mut window), row(&desk, "b")), (vec![], None));
}

#[test]
fn only_the_original_machine_can_resume_a_plugin_action_run() {
    use deckhand_protocol::{id::MachineId, plugin::PluginCall};
    let mut desk = Desk::new();
    let mut hub = desk.pairs(a_machine()).unwrap();
    let mut other = desk.pairs(the_machine(MachineId([8; 8]))).unwrap();
    let id = RequestId { epoch: hub.epoch, client: hub.run, seq: 1.into() };
    // Stand in for an approved plugin handler after the machine envelope was opened.
    let call = PluginCall { generation: None, plugin: "notes".parse().unwrap(), package: Sha256([5; 32]), action: Line::new("show").unwrap(), args: None, session: None };
    let plugin = Caller::Plugin { plugin: call.plugin.clone() };
    let asked = requests::Asked::new(desk.model(), id, plugin, None, call.into(), UnitNo::default());
    desk.core.life.let_in(asked.clone());
    desk.core
        .unit(Some(id), |cx| {
            cx.model[Probe].set("action", "done");
            Ok(Told::Reply(done()))
        })
        .unwrap();
    desk.restart(Ends::Killed);
    assert!(desk.model().engine.requests.get(&id).is_some());
    other.run = hub.run;
    assert_eq!(desk.tries_to_come_back(&mut other).unwrap_err().code(), ErrorCode::AlreadyExists);
    desk.comes_back(&mut hub);
    assert!(matches!(desk.core.known(&asked), Known::Over(answer) if !matches!(&answer, Final::Refused(no) if no.refusal.code() == ErrorCode::RequestReused)));
}
