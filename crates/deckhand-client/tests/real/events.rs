//! What happens in the core, as it comes to whoever listens.

use deckhand_client::{Answer, Client, Heard, Who};
use deckhand_protocol::{
    message::{CommandEvent, EventsSubscribe, Happened},
    text::Secret,
};
use serde_json::json;

use crate::rig::{CLOSE, Core, close, done, in_ms, soon};

fn all() -> EventsSubscribe {
    EventsSubscribe { only: None, session: None, project: None, harness: None, since: None }
}
/// Somebody else, of whose commands a script hears.
fn agent(core: &mut Core) -> Client {
    core.does(json!({ "do": "comes", "peer": { "kind": "agent", "agent": "agt_1", "level": "free", "token": "a" } }));
    let agent = Client::connect(core.place_of(Who::Program { token: Secret::new("a") }), soon()).unwrap();
    core.does(json!({ "do": "comes", "peer": { "kind": "script", "token": crate::rig::TOKEN } }));
    agent
}
/// Which tab the next event is about. `None`: some were missed.
fn tab(client: &mut Client) -> Option<String> {
    match client.next_event(soon()).unwrap().expect("one comes") {
        Heard::Missed => None,
        Heard::Event(event) => {
            let Happened::Command(CommandEvent { arguments, .. }) = event.what else { panic!("{event:?}") };
            Some(arguments.unwrap().read::<serde_json::Value>().unwrap()["tab"].as_str().unwrap().into())
        }
    }
}

#[test]
fn they_come_in_their_order_also_in_the_middle_of_a_call() {
    let mut core = Core::new();
    let (mut client, mut agent) = (core.client(), agent(&mut core));
    core.plans(CLOSE, done());
    client.listen(all(), soon()).unwrap();
    assert!(matches!(client.call(close(1), soon()), Ok(Answer::Done(_))), "of its own it isn't told");
    for n in 2..=4 {
        assert!(matches!(agent.call(close(n), soon()), Ok(Answer::Done(_))));
    }
    assert!(matches!(client.call(close(5), soon()), Ok(Answer::Done(_))));
    assert_eq!([(); 3].map(|()| tab(&mut client)), ["tab_2", "tab_3", "tab_4"].map(|tab| Some(tab.into())));
    assert_eq!(client.next_event(in_ms(50)), Ok(None));
}

#[test]
fn those_that_a_lost_link_took_come_again_and_those_that_are_gone_are_said_to_be() {
    let mut core = Core::new();
    let mut client = core.client();
    core.plans(CLOSE, done());
    client.listen(all(), soon()).unwrap();
    let mut other = agent(&mut core);
    let mut closes = |n| assert!(matches!(other.call(close(n), soon()), Ok(Answer::Done(_))));
    closes(1);
    assert_eq!(tab(&mut client), Some("tab_1".into()));
    // Only the listener's link is lost: the next bytes that go to a client are an event for it.
    core.does(json!({ "do": "cuts", "to_client": 10 }));
    closes(2);
    closes(3);
    assert_eq!([(); 2].map(|()| tab(&mut client)), ["tab_2", "tab_3"].map(|tab| Some(tab.into())));
    core.does(json!({ "do": "restart", "keeps_store": true }));
    assert_eq!(tab(&mut client), None, "the next core knows nothing of those before it");
}
