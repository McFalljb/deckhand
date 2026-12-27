//! Who comes with what the user gave them, and what they may.

use deckhand_protocol::{
    command::desk::{PolicySet, TokenCopyControl},
    hello::{Client, ProgramHello},
    message::CallWhat,
    policy::{Act, Decision, PolicyChange, PolicyScript},
    which::{Place, Yes},
};
use serde_json::json;

use super::*;

/// Whoever is in by a control token may what scripts may at that moment, and only as long as it is good.
#[test]
fn whoever_comes_with_a_control_token_follows_the_policy_and_goes_with_it() {
    type Takes = fn(&mut Cx<'_>, &Secret);
    let ends: [Takes; 2] = [|cx, token| tokens::take_back(cx, &tokens::hash(token)), |cx, _| tokens::revoke(cx, |of| *of == Caller::Script {})];
    let comes = |desk: &mut Desk, token: &Secret| {
        let ours = Peer::Program { line: vec![program(300)], ours: None };
        desk.opens(ours, Client::Program(ProgramHello { token: token.clone() }))
    };
    for takes in ends {
        let mut desk = Desk::new();
        let mut window = desk.window();
        desk.asks(&mut window, TokenCopyControl {});
        let said = desk.hears(&mut window);
        let copied = said.iter().find_map(|it| if let CoreMessage::Call(Call { call, what: CallWhat::CopySecret(it) }) = it { Some((*call, it.secret.reveal().to_string())) } else { None });
        let (call, text) = copied.unwrap_or_else(|| panic!("{said:?}"));
        let token = Secret::new(text.rsplit_once("DECKHAND_TOKEN='").unwrap().1.trim_end_matches("'\n"));
        desk.answers(&window, call, done());
        desk.hears(&mut window);
        let mut script = comes(&mut desk, &token).unwrap();
        let write: Command = serde_json::from_value(json!({ "type": "skill.scope", "skill": "tidy", "scope": { "all": true } })).unwrap();
        for (decision, is) in [(Decision::Allow, Pending), (Decision::Deny, Refused(ErrorCode::NotPermitted))] {
            let change = PolicyChange::Script(PolicyScript { act: Act::Customise, decision });
            desk.asks(&mut window, PolicySet { change, place: Place::Default(Yes) });
            assert_eq!(desk.answer(&mut window), Done);
            desk.asks(&mut script, write.clone());
            assert_eq!(desk.answer(&mut script), is, "{decision:?}");
        }
        desk.does(|cx| takes(cx, &token));
        assert!(desk.there.0.borrow().dropped.contains(&script.link));
        assert_eq!((comes(&mut desk, &token).map(drop).map_err(|why| why.code()), tokens::copies(desk.model())), (Err(ErrorCode::UnknownToken), 0));
    }
}
