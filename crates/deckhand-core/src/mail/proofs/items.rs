//! **An answer reaches whoever asked, once, where they asked it, and nobody else.** Beside a few orders by hand, many made-up ones against
//! a list that a reader keeps (`every_order`).

use deckhand_protocol::{plugin::PluginCapability, policy::Reach};
use proptest::prelude::*;

use super::*;
use crate::{engine::testing::for_script, limits::*, mail::Mail};

/// Asks by this name, and its revision.
fn asks(team: &mut Team, name: &str, question: &str) -> u64 {
    team.agent("action_item.set", json!({ "item": name, "question": question, "options": [{ "label": "SQLite" }, { "label": "Postgres" }] })).unwrap();
    rev_of(team, name)
}
fn rev_of(team: &mut Team, name: &str) -> u64 {
    let all = listed(team);
    all.iter().find(|it| it["asked"]["item"] == name).unwrap_or_else(|| panic!("{name} isn't in {all:?}"))["rev"].as_u64().unwrap()
}
fn listed(team: &mut Team) -> Vec<Value> {
    team.agent("action_item.list", json!({})).unwrap()["items"].as_array().unwrap().clone()
}
/// Its tab, as it finds that itself on the desk.
fn own(team: &mut Team) -> AgentTab {
    let all = team.agent("state.get", json!({ "select": { "kind": "agent", "agent": "agt_1" } })).unwrap();
    serde_json::from_value(all["tabs"][0]["shows"].clone()).unwrap()
}
fn answer(name: &str, rev: u64, more: Value) -> Value {
    let mut all = json!({ "agent": "agt_1", "item": name, "rev": rev });
    all.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    all
}
/// The names of those that the user is shown, with what stands there of an answer.
fn seen(shown: &AgentTab) -> Vec<(String, String)> {
    let state = |it: &Value| match it["state"]["state"].as_str().unwrap() {
        "answered" => format!("{}{}", if it["state"]["held"] == true { "held: " } else { "" }, answer_in(it)),
        other => other.into(),
    };
    shown.action_items.iter().flatten().map(|it| serde_json::to_value(it).unwrap()).map(|it| (it["asked"]["item"].as_str().unwrap().into(), state(&it))).collect()
}
fn of(name: &str, state: &str) -> (String, String) {
    (name.into(), state.into())
}

#[test]
fn it_goes_on_and_is_told_the_answer_when_its_turn_is_over() {
    let mut team = Team::new();
    team.turn(true);
    let rev = asks(&mut team, "database", "Which one?");
    assert_eq!(seen(&team.shown()), [of("database", "open")]);
    assert_eq!(code(team.user("action_item.answer", answer("database", rev, json!({})))), ErrorCode::BadArguments, "nothing at all");
    team.user("action_item.answer", answer("database", rev, json!({ "chosen": [1, 1], "text": "The \u{202e}new one" }))).unwrap();
    assert_eq!((team.told(), seen(&team.shown())), (vec![], vec![of("database", "Postgres + \"The \\u{202e}new one\"")]), "it is at work");
    // Until it has the answer, it can neither change nor take back what was answered.
    let other = json!({ "item": "database", "question": "Which one now?" });
    assert_eq!([code(team.agent("action_item.set", other.clone())), code(team.agent("action_item.withdraw", json!({ "item": "database" })))], [ErrorCode::AlreadyAnswered; 2]);

    // The user changes it: the agent hears only the last one.
    let changed = json!({ "chosen": [0], "changes": 1 });
    assert_eq!(code(team.user("action_item.answer", answer("database", rev, json!({ "chosen": [0] })))), ErrorCode::AlreadyAnswered);
    team.user("action_item.answer", answer("database", rev, changed.clone())).unwrap();
    assert_eq!(code(team.user("action_item.answer", answer("database", rev, changed))), ErrorCode::Stale, "from another window, about the first one");
    team.turn(false);
    assert_eq!((team.told(), team.told()), (vec![(rev, "SQLite".into())], vec![]));
    assert_eq!((seen(&team.shown()), answer_in(&listed(&mut team)[0])), (vec![], "SQLite".into()), "it has it, and can look again");

    // The same again is nothing new. Something else is another question, and the old one isn't answered any more.
    assert_eq!(asks(&mut team, "database", "Which one?"), rev);
    team.agent("action_item.set", other).unwrap();
    assert!(rev_of(&mut team, "database") > rev);
    for late in [json!({ "text": "Late", "changes": 2 }), json!({ "text": "Late" })] {
        assert_eq!(code(team.user("action_item.answer", answer("database", rev, late))), ErrorCode::Stale, "it was for the old one");
    }
    team.agent("action_item.withdraw", json!({ "item": "database" })).unwrap();
    let rev = rev_of(&mut team, "database");
    assert_eq!((seen(&team.shown()), code(team.user("action_item.answer", answer("database", rev, json!({ "text": "Late" }))))), (vec![], ErrorCode::Stale));
}

#[test]
pub(crate) fn it_says_which_answers_it_takes() {
    let mut team = Team::new();
    let options = json!([{ "label": "Red" }, { "label": "Green" }]);
    for (more, says, wants) in [
        (json!({ "options": options }), json!({ "text": "Blue" }), None),
        (json!({ "options": options }), json!({ "chosen": [0, 1] }), Some(ErrorCode::BadArguments)),
        (json!({ "options": options, "several": true }), json!({ "chosen": [1, 0] }), None),
        (json!({ "options": options, "only_options": true }), json!({ "chosen": [0], "text": "Blue" }), Some(ErrorCode::BadArguments)),
        (json!({ "options": options, "only_options": true }), json!({ "chosen": [2] }), Some(ErrorCode::BadArguments)),
        (json!({ "only_options": true }), json!({ "text": "Blue" }), None),
        (json!({}), json!({ "text": "x".repeat(ANSWER_BYTES_MAX) }), None),
        (json!({}), json!({ "text": "x".repeat(ANSWER_BYTES_MAX + 1) }), Some(ErrorCode::BadArguments)),
    ] {
        let mut it = json!({ "item": "colour", "question": format!("Which one? {}", team.child) });
        team.child += 1;
        it.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        team.agent("action_item.set", it).unwrap();
        let rev = rev_of(&mut team, "colour");
        assert_eq!(team.user("action_item.answer", answer("colour", rev, says.clone())).err().map(|it| it.code()), wants, "{more}, {says}");
        assert_eq!(team.told().len(), usize::from(wants.is_none()));
    }
}

/// What the user wrote is for the agent. A script, a plugin and another agent see that there is an answer.
#[test]
fn only_the_two_are_told_what_the_answer_is() {
    let mut team = Team::new();
    has_an_agent(&mut team.desk, 2);
    let mut other = integration(&mut team.desk, 2, &ABILITIES);
    let mut readers = [team.desk.browser(), team.desk.program(for_script()), team.desk.plugin("looks", PluginCapability::ALL)];
    team.turn(true);
    let rev = asks(&mut team, "database", "Is it in /home/ada/data? password=hunter2horse");
    team.user("action_item.answer", answer("database", rev, json!({ "chosen": [0], "text": "swordfish, in /home/ada/fish" }))).unwrap();
    let mut told = vec![];
    for who in &mut readers {
        team.desk.watch(who, &[ViewName::Tabs]);
        told.push(serde_json::to_string(&team.seen_by(who)).unwrap());
    }
    assert!(told.iter().all(|it| it.contains("\"answered\"") && !it.contains("hunter2horse")), "{told:?}");
    assert_eq!(
        told.iter().map(|it| (it.contains("swordfish"), it.contains("/home/ada"), it.contains("\"chosen\":[]"))).collect::<Vec<_>>(),
        [(true, false, false), (false, true, true), (false, true, true)]
    );
    assert!(told[0].contains("\"shortened\":true"));
    // Another agent has a list of its own, and answers for nobody.
    let list = said(&mut team.desk, &mut other, command("action_item.list", json!({}))).unwrap();
    assert_eq!(list["items"], json!([]));
    assert_eq!(code(said(&mut team.desk, &mut other, command("action_item.withdraw", json!({ "item": "database" })))), ErrorCode::NotFound);
    for who in [&mut other, &mut readers[1]] {
        assert!(said(&mut team.desk, who, command("action_item.answer", answer("database", rev, json!({ "text": "No", "changes": 1 })))).is_err());
    }
    // One without a tab has nowhere to ask it.
    let mut none = team.desk.agent(3, Level::Free);
    let refused = said(&mut team.desk, &mut none, command("action_item.set", json!({ "item": "a", "question": "What?" }))).unwrap_err();
    assert!(refused.code() == ErrorCode::Unsupported && refused.message().contains("ask_user"));
}

#[test]
pub(crate) fn twenty_wait_and_fifty_more_are_kept() {
    let mut team = Team::new();
    for n in 0..ITEMS_MAX {
        team.agent("action_item.set", json!({ "item": format!("q{n}"), "question": "Which one?" })).unwrap();
    }
    let one_more = json!({ "item": "more", "question": "And this?" });
    assert_eq!(code(team.agent("action_item.set", one_more.clone())), ErrorCode::QueueFull);
    asks(&mut team, "q0", "This one?");
    // An answer that is on its way counts, and one that it has doesn't.
    team.turn(true);
    let rev = rev_of(&mut team, "q0");
    team.user("action_item.answer", answer("q0", rev, json!({ "chosen": [0] }))).unwrap();
    assert_eq!(code(team.agent("action_item.set", one_more.clone())), ErrorCode::QueueFull);
    team.turn(false);
    assert_eq!(team.told().len(), 1);
    team.agent("action_item.set", one_more).unwrap();
    team.agent("action_item.withdraw", json!({ "item": "more" })).unwrap();
    for n in 0..=ITEMS_KEPT_MAX {
        team.agent("action_item.set", json!({ "item": format!("old{n}"), "question": "Which one?" })).unwrap();
        team.agent("action_item.withdraw", json!({ "item": format!("old{n}") })).unwrap();
    }
    let names: Vec<_> = listed(&mut team).iter().map(|it| it["asked"]["item"].as_str().unwrap().to_string()).collect();
    assert_eq!((names.len(), names.contains(&"q1".into()), names.contains(&"old0".into()), names.contains(&"old1".into())), (ITEMS_MAX - 1 + ITEMS_KEPT_MAX, true, false, true));
}

#[test]
pub(crate) fn what_is_too_long_is_refused_and_not_cut() {
    let mut team = Team::new();
    let long = |field: &str, at_most: usize| [(at_most, true), (at_most + 1, false)].map(|(n, fits)| (field.to_string(), n, fits));
    let all = [
        ("item", ITEM_NAME_BYTES_MAX),
        ("question", ITEM_LINE_BYTES_MAX),
        ("label", ITEM_LINE_BYTES_MAX),
        ("about", ITEM_ABOUT_BYTES_MAX),
        ("context", ITEM_CONTEXT_BYTES_MAX),
        ("otherwise", ITEM_ABOUT_BYTES_MAX),
    ];
    for (field, n, fits) in all.into_iter().flat_map(|(field, at_most)| long(field, at_most)) {
        let mut it = json!({ "item": "a", "question": "What?", "options": [{ "label": "One" }] });
        *(if ["label", "about"].contains(&&*field) { &mut it["options"][0][&field] } else { &mut it[&field] }) = "x".repeat(n).into();
        assert_eq!(team.agent("action_item.set", it).err().map(|it| it.code()), (!fits).then_some(ErrorCode::BadArguments), "{field}: {n}");
    }
    for bad in [json!({ "item": "a b" }), json!({ "item": "" }), json!({ "question": " " }), json!({ "options": [{ "label": "" }] }), json!({ "options": vec![json!({ "label": "x" }); 13] })] {
        let mut it = json!({ "item": "a", "question": "What?" });
        it.as_object_mut().unwrap().extend(bad.as_object().unwrap().clone());
        assert_eq!(code(team.agent("action_item.set", it)), ErrorCode::BadArguments, "{bad}");
    }
}

/// The agent hears an answer where it asked, also after the next start of the core, and nobody there once another conversation runs.
#[test]
fn an_answer_waits_until_it_is_back_where_it_asked() {
    let mut team = Team::new();
    team.is_at("a");
    team.turn(true);
    let (one, other) = (asks(&mut team, "one", "Which one?"), asks(&mut team, "other", "Which other?"));
    team.user("action_item.answer", answer("one", one, json!({ "chosen": [0] }))).unwrap();
    // It goes elsewhere before it was given that. What was asked there isn't asked here, and the same name is free.
    team.is_at("b");
    team.turn(false);
    assert_eq!((team.told(), seen(&team.shown())), (vec![], vec![of("one", "held: SQLite")]));
    let new = asks(&mut team, "one", "Which one here?");
    assert!(new > other);
    team.user("action_item.answer", answer("other", other, json!({ "chosen": [1] }))).unwrap();
    team.user("action_item.answer", answer("one", new, json!({ "text": "None" }))).unwrap();
    assert_eq!(team.told(), [(new, " + \"None\"".into())]);
    team.again(Ends::Killed);
    assert_eq!(seen(&team.shown()), [of("one", "held: SQLite"), of("other", "held: Postgres")]);
    team.is_at("a");
    assert_eq!(team.told(), [(one, "SQLite".into()), (other, "Postgres".into())]);
    // It has them, and hears them no more.
    team.is_at("b");
    team.is_at("a");
    assert_eq!(team.told(), []);
    let last = asks(&mut team, "last", "And now?");
    team.reports(json!([]), Some(json!({ "conversation": "conv_two", "resumed": false })));
    assert_eq!((listed(&mut team).len(), seen(&team.shown())), (0, vec![]));
    assert_eq!(code(team.user("action_item.answer", answer("last", last, json!({ "chosen": [0] })))), ErrorCode::Stale);
    assert!(asks(&mut team, "last", "And now?") > last, "no revision is used twice");
    team.desk.does(|cx| {
        let closes = sessions::Closes { tabs: vec![tab(1)], session: None, comments: None, after: cx.unit() };
        sessions::change(cx, SessionId::here(1), sessions::Change::Close(closes)).unwrap();
    });
    assert_eq!((team.desk.model()[Mail].items.len(), team.desk.model()[Mail].askers.len()), (0, 0));
}
/// What is given with an answer to a `wait`, as the news of now and as the last ones.
fn waits(team: &mut Team) -> [usize; 2] {
    let reply = team.agent("wait", json!({})).unwrap();
    ["news", "last"].map(|of| reply[of].as_array().map_or(0, Vec::len))
}
const LEFT: &str = "elsewhere nobody is told it";
/// Whether it said already that it has shown it or not: an answer is only told where it was asked.
#[test]
fn an_answer_that_was_given_isnt_told_elsewhere() {
    let mut team = Team::new();
    team.is_at("a");
    let (known, given) = (asks(&mut team, "known", "Which one?"), asks(&mut team, "given", "Which other?"));
    team.user("action_item.answer", answer("known", known, json!({ "chosen": [1] }))).unwrap();
    assert_eq!(team.told(), [(known, "Postgres".into())]);
    assert_eq!(waits(&mut team), [0, 1]);
    team.user("action_item.answer", answer("given", given, json!({ "chosen": [0] }))).unwrap();
    assert_eq!(team.given(), [(given, "SQLite".into())]);
    // It goes elsewhere, and nobody knows whether it has shown that.
    team.is_at("b");
    assert_eq!((team.given(), waits(&mut team), team.given()), (vec![], [0, 0], vec![]), "{LEFT}");
    assert_eq!((seen(&team.shown()), seen(&own(&mut team))), (vec![of("given", "held: SQLite")], vec![]), "{LEFT}, and it doesn't find it on the desk");
    // Its link breaks, and it is there again: still elsewhere.
    let old = team.link.clone();
    team.desk.hangs_up(&old);
    team.link = integration(&mut team.desk, 1, &ABILITIES);
    team.reports(json!([{ "fact": "now", "turn": false, "running": [], "dialogs": [] }]), Some(json!({ "conversation": "conv_one", "position": "b" })));
    assert_eq!((team.given(), waits(&mut team)), (vec![], [0, 0]), "{LEFT}");
    // What it was given can have been read, so it isn't changed. And that somebody says so late is no word of where they are now.
    let change = answer("given", given, json!({ "chosen": [1], "changes": 1 }));
    assert_eq!(code(team.user("action_item.answer", change.clone())), ErrorCode::AlreadyAnswered);
    team.has_shown();
    assert_eq!(seen(&team.shown()), [of("given", "held: SQLite")]);
    team.turn(true);
    team.is_at("a");
    assert_eq!(seen(&own(&mut team)), [of("given", "SQLite")], "here it is its own");
    assert_eq!(code(team.user("action_item.answer", change)), ErrorCode::AlreadyAnswered, "also while it waits there once more");
    team.turn(false);
    assert_eq!((team.told(), seen(&team.shown())), (vec![(given, "SQLite".into())], vec![]));
}
/// The report that says where it is takes nothing along that was for where it was, and what is for there.
#[test]
fn a_report_takes_along_only_what_is_for_where_it_says_it_is() {
    let mut team = Team::new();
    team.is_at("a");
    team.turn(true);
    let rev = asks(&mut team, "one", "Which one?");
    team.user("action_item.answer", answer("one", rev, json!({ "chosen": [0] }))).unwrap();
    let mut takes = |position: &str, conversation: &str| {
        let report = json!({ "facts": [], "takes_news": true, "conversation": { "conversation": conversation, "position": position } });
        let reply = team.agent("agent.report", report).unwrap();
        (reply["news"].as_array().map_or(0, Vec::len), seen(&team.shown()))
    };
    assert_eq!(takes("b", "conv_one"), (0, vec![of("one", "held: SQLite")]), "{LEFT}");
    assert_eq!(takes("a", "conv_one"), (1, vec![of("one", "SQLite")]), "it is back");
    // Another conversation, at a place that is called the same: it has asked nothing.
    assert_eq!(takes("a", "conv_two"), (0, vec![]));
    let rev = asks(&mut team, "one", "Which one?");
    team.reports(json!([]), Some(json!({ "conversation": "conv_two", "position": "b" })));
    assert_eq!(seen(&team.shown()), [], "nobody has forgotten where it was");
    team.user("action_item.answer", answer("one", rev, json!({ "chosen": [0] }))).unwrap();
    assert_eq!(seen(&team.shown()), [of("one", "held: SQLite")]);
}
/// An answer that is still to be told is never among the old ones, wherever it is for, and counts among those that wait.
#[test]
fn an_answer_that_waits_elsewhere_counts_and_is_never_dropped() {
    let mut team = Team::new();
    team.is_at("a");
    team.turn(true);
    let held: Vec<_> = (0..2).map(|n| (asks(&mut team, &format!("held{n}"), "Which one?"), "SQLite".to_string())).collect();
    for (n, (rev, _)) in held.iter().enumerate() {
        team.user("action_item.answer", answer(&format!("held{n}"), *rev, json!({ "chosen": [0] }))).unwrap();
    }
    team.is_at("b");
    for n in 0..=ITEMS_KEPT_MAX {
        asks(&mut team, &format!("old{n}"), "Which one?");
        team.agent("action_item.withdraw", json!({ "item": format!("old{n}") })).unwrap();
    }
    for n in held.len()..ITEMS_MAX {
        asks(&mut team, &format!("q{n}"), "Which one?");
    }
    let more = json!({ "item": "more", "question": "And this?" });
    assert_eq!(code(team.agent("action_item.set", more.clone())), ErrorCode::QueueFull);
    assert_eq!(team.shown().action_items.unwrap().len(), ITEMS_MAX);
    team.is_at("a");
    team.turn(false);
    assert_eq!(team.told(), held);
    team.is_at("b");
    team.agent("action_item.set", more).unwrap();
}
/// Twenty wait, wherever it asked them. An open question from elsewhere gives way to a new one, the oldest first. An answer never does.
#[test]
fn twenty_wait_in_all_the_places_together() {
    let mut team = Team::new();
    team.is_at("a");
    team.turn(true);
    let there: Vec<_> = (0..ITEMS_MAX).map(|n| (format!("q{n}"), asks(&mut team, &format!("q{n}"), "Which one?"))).collect();
    team.is_at("b");
    let here = asks(&mut team, "here", "Which one here?");
    team.user("action_item.answer", answer("here", here, json!({ "chosen": [1] }))).unwrap();
    team.is_at("a");
    let wants: Vec<_> = there[1..].iter().map(|(name, _)| of(name, "open")).chain([of("here", "held: Postgres")]).collect();
    assert_eq!(seen(&team.shown()), wants, "the oldest gave way");
    // All that wait have an answer by now, and nobody was shown one: nothing gives way.
    team.is_at("b");
    for (name, rev) in &there[1..] {
        team.user("action_item.answer", answer(name, *rev, json!({ "chosen": [0] }))).unwrap();
    }
    assert_eq!(code(team.agent("action_item.set", json!({ "item": "more", "question": "And this?" }))), ErrorCode::QueueFull);
    assert_eq!(team.shown().action_items.unwrap().len(), ITEMS_MAX);
    team.turn(false);
    assert_eq!(team.told(), [(here, "Postgres".into())]);
    team.is_at("a");
    assert_eq!(team.told(), there[1..].iter().map(|(_, rev)| (*rev, "SQLite".into())).collect::<Vec<_>>());
}
/// Of those that are over the last fifty are kept, also when the last one is over only once it says that it was shown the answer.
#[test]
fn one_that_is_over_once_it_was_shown_takes_the_place_of_the_oldest() {
    for says_with_wait in [false, true] {
        let mut team = Team::new();
        for n in 0..ITEMS_KEPT_MAX {
            asks(&mut team, &format!("old{n}"), "Which one?");
            team.agent("action_item.withdraw", json!({ "item": format!("old{n}") })).unwrap();
        }
        let rev = asks(&mut team, "last", "Which one?");
        team.user("action_item.answer", answer("last", rev, json!({ "chosen": [0] }))).unwrap();
        assert_eq!((team.given().len(), listed(&mut team).len()), (1, ITEMS_KEPT_MAX + 1), "nobody knows yet whether it has it");
        if says_with_wait {
            let seen = team.had;
            team.agent("wait", json!({ "seen": seen })).unwrap();
        } else {
            team.has_shown();
        }
        let left = listed(&mut team);
        assert_eq!((left.len(), &left[0]["asked"]["item"], &left[ITEMS_KEPT_MAX - 1]["asked"]["item"]), (ITEMS_KEPT_MAX, &json!("old1"), &json!("last")));
    }
}
/// An older question that is answered and acknowledged after 50 newer ones were withdrawn stays in the kept list with its full answer,
/// including when upgrading a store whose earlier withdrawals had no `over` field yet.
#[test]
fn an_old_question_answered_after_fifty_withdrawn_ones_keeps_its_full_answer_when_shown() {
    for pre_fix_store in [false, true] {
        let mut team = Team::new();
        let long_context = "c".repeat(ITEM_CONTEXT_BYTES_MAX);
        team.agent("action_item.set", json!({ "item": "early", "question": "Which one?", "context": long_context })).unwrap();
        let early = rev_of(&mut team, "early");
        for n in 0..ITEMS_KEPT_MAX {
            asks(&mut team, &format!("old{n}"), "Which one?");
            team.agent("action_item.withdraw", json!({ "item": format!("old{n}") })).unwrap();
        }
        if pre_fix_store {
            for ((table, _), raw) in &mut team.desk.there.0.borrow_mut().store {
                if table == "action_items" {
                    let mut row: Value = serde_json::from_str(raw).unwrap();
                    row.as_object_mut().unwrap().remove("over");
                    *raw = serde_json::to_string(&row).unwrap();
                }
            }
            team.again(Ends::Killed);
        }
        let full_answer = "a".repeat(ANSWER_BYTES_MAX);
        team.user("action_item.answer", answer("early", early, json!({ "text": full_answer }))).unwrap();
        let given = team.given();
        assert_eq!(given.len(), 1);
        assert!(given[0].1.len() < full_answer.len(), "notice was shortened and points the agent to action_item.list");
        team.has_shown();
        let left = listed(&mut team);
        assert_eq!(left.len(), ITEMS_KEPT_MAX);
        let kept = left.iter().find(|it| it["asked"]["item"] == "early").expect("the just-acknowledged answer stays");
        assert_eq!(kept["state"]["text"], json!(full_answer));
        assert!(!left.iter().any(|it| it["asked"]["item"] == "old0"), "the oldest-finished withdrawn question went instead");
    }
}
/// Unreadable `agent_news` or `agent_told` on downgrade neither panics startup checks, breaks another agent's pruning,
/// loses a held answer's delivery on upgrade, nor lets new questions steal an unreadable answer's waiting slot.
#[test]
fn unreadable_agent_news_on_restart_neither_panics_nor_gives_its_slot_away() {
    let mut team = Team::new();
    for n in 0..ITEMS_KEPT_MAX {
        asks(&mut team, &format!("old{n}"), "Which one?");
        team.agent("action_item.withdraw", json!({ "item": format!("old{n}") })).unwrap();
    }
    team.turn(true);
    let rev = asks(&mut team, "waiting", "Which one?");
    team.user("action_item.answer", answer("waiting", rev, json!({ "chosen": [0] }))).unwrap();
    let key = ("agent_news".to_string(), "[\"agt_1\",1]".to_string());
    let saved = team.desk.there.0.borrow_mut().store.insert(key.clone(), "{\"new\":true}".into()).unwrap();
    // Restart on an older build that cannot read agt_1's agent_news row: check() passes, 19 more fill its 20 slots,
    // and a second agent's own 50-item pruning is completely unaffected.
    team.again(Ends::Killed);
    team.turn(true);
    for n in 0..(ITEMS_MAX - 1) {
        asks(&mut team, &format!("new{n}"), "Which one?");
    }
    assert_eq!(code(team.agent("action_item.set", json!({ "item": "too_many", "question": "And this?" }))), ErrorCode::QueueFull);
    has_an_agent(&mut team.desk, 2);
    let mut other = integration(&mut team.desk, 2, &ABILITIES);
    team.desk.does(|cx| activity::began(cx, agent(2), ChildKey::new(99).unwrap()));
    team.desk.asks(&mut other, command("agent.report", json!({ "facts": [{ "fact": "now", "turn": false, "running": [], "dialogs": [] }] })));
    let _ = team.desk.hears(&mut other);
    for n in 0..ITEMS_KEPT_MAX {
        let name = format!("b{n}");
        said(&mut team.desk, &mut other, command("action_item.set", json!({ "item": name, "question": "Which?" }))).unwrap();
        said(&mut team.desk, &mut other, command("action_item.withdraw", json!({ "item": name }))).unwrap();
    }
    said(&mut team.desk, &mut other, command("action_item.set", json!({ "item": "blast", "question": "Which?" }))).unwrap();
    let blast_rev = said(&mut team.desk, &mut other, command("action_item.list", json!({}))).unwrap()["items"].as_array().unwrap().last().unwrap()["rev"].as_u64().unwrap();
    team.user("action_item.answer", json!({ "agent": "agt_2", "item": "blast", "rev": blast_rev, "text": "yes" })).unwrap();
    team.desk.later(Duration::ZERO);
    let seq = team.desk.hears(&mut other).into_iter().filter_map(|it| if let CoreMessage::News(it) = it { it.news.last().map(|n| n.seq) } else { None }).next_back().unwrap();
    team.desk.says(&other, &ClientMessage::NewsSeen(NewsSeen { seq }));
    let left = said(&mut team.desk, &mut other, command("action_item.list", json!({}))).unwrap()["items"].as_array().unwrap().len();
    assert_eq!(left, ITEMS_KEPT_MAX, "agt_2 prunes cleanly despite agt_1's unreadable row");
    // Even if agt_2's acknowledged answer is a legacy row without `over`, agt_1's unreadable row does not make agt_2 treat it as waiting.
    let blast_key = ("action_items".to_string(), format!("[\"agt_2\",{blast_rev}]"));
    if let Some(raw) = team.desk.there.0.borrow_mut().store.get_mut(&blast_key) {
        let mut row: Value = serde_json::from_str(raw).unwrap();
        row.as_object_mut().unwrap().remove("over");
        *raw = serde_json::to_string(&row).unwrap();
    }
    team.again(Ends::Killed);
    assert!(team.seen_by(&mut team.window.clone()).action_items.is_some());
    assert!(team.desk.hears(&mut team.window).is_empty());
    let agt2_shown = {
        let TabShows::Agent(it) = &team.window.views.views().tabs.as_ref().unwrap().0[&tab(2)].shows else { panic!("agt_2") };
        it.action_items.clone()
    };
    assert!(agt2_shown.is_none(), "agt_2's legacy acknowledged answer stays over despite agt_1's unreadable agent_news");
    // Returning to the newer build that reads agt_1's row keeps both bounds intact for both agents.
    team.desk.there.0.borrow_mut().store.insert(key, saved);
    team.again(Ends::Killed);
    assert_eq!(team.told(), [(rev, "SQLite".into())]);

    // Unreadable agent_told: agent commands refuse CoreOutdated rather than operating on stale branch B, and upgrade restores delivery.
    let mut team = Team::new();
    team.is_at("a");
    team.turn(true);
    let held = asks(&mut team, "held_q", "Which?");
    team.is_at("b");
    team.user("action_item.answer", answer("held_q", held, json!({ "chosen": [1] }))).unwrap();
    let told_key = ("agent_told".to_string(), "\"agt_1\"".to_string());
    let saved_told = team.desk.there.0.borrow_mut().store.insert(told_key.clone(), "{\"new\":true}".into());
    team.again(Ends::Killed);
    assert_eq!(code(team.user("action_item.answer", answer("held_q", held, json!({ "chosen": [0], "changes": 1 })))), ErrorCode::CoreOutdated);
    team.is_at("a");
    assert_eq!(code(team.agent("action_item.list", json!({}))), ErrorCode::CoreOutdated);
    assert_eq!(code(team.agent("action_item.set", json!({ "item": "other", "question": "Which?" }))), ErrorCode::CoreOutdated);
    assert_eq!(code(team.agent("action_item.withdraw", json!({ "item": "held_q" }))), ErrorCode::CoreOutdated);
    assert!(own(&mut team).action_items.is_none(), "agent's own state.get hides stale branch items while agent_told is unreadable");
    // Upgrade restores agent_told: check() holds and reporting branch "a" now delivers the held answer.
    match saved_told {
        Some(raw) => _ = team.desk.there.0.borrow_mut().store.insert(told_key, raw),
        None => _ = team.desk.there.0.borrow_mut().store.remove(&told_key),
    }
    team.again(Ends::Killed);
    team.is_at("a");
    assert_eq!(team.told(), [(held, "Postgres".into())]);
}
/// Whoever watches it hears that it is done when it is, and not in the moment in which one answer takes the place of another.
#[test]
fn it_isnt_done_while_an_answer_is_about_to_come() {
    for how in ["it goes where another waits", "it says so with the end of its turn", "the user changes one that waits"] {
        let mut team = Team::new();
        has_an_agent(&mut team.desk, 2);
        team.desk.may(2, Level::Free, Some(Reach::AllLocal));
        let mut other = integration(&mut team.desk, 2, &ABILITIES);
        team.desk.does(|cx| activity::began(cx, agent(2), ChildKey::new(200).unwrap()));
        said(&mut team.desk, &mut other, command("agent.report", json!({ "facts": [{ "fact": "now", "turn": false, "running": [], "dialogs": [] }] }))).unwrap();
        let watches = |team: &mut Team, other: &mut Someone| {
            let reply = said(&mut team.desk, other, command("agent.watch", json!({ "agent": "agt_1", "on": ["finished"] }))).unwrap();
            assert_eq!(reply["already"], Value::Null, "{how}: it isn't done yet");
        };
        let hears = |team: &mut Team, other: &mut Someone| {
            team.desk.later(Duration::ZERO);
            let news = team.desk.hears(other).into_iter().filter_map(|it| if let CoreMessage::News(it) = it { Some(it.news) } else { None }).flatten();
            news.map(|it| serde_json::to_value(&it.news).unwrap()["happened"].clone()).collect::<Vec<_>>()
        };
        team.is_at("b");
        let there = asks(&mut team, "there", "Which one there?");
        team.is_at("a");
        let here = asks(&mut team, "here", "Which one here?");
        let last = if how == "the user changes one that waits" {
            // (nothing takes it there by itself, so it is still to be told)
            let old = std::mem::replace(&mut team.link, integration(&mut team.desk, 1, &[IntegrationAbility::Panels]));
            team.desk.hangs_up(&old);
            team.reports(json!([{ "fact": "now", "turn": false, "running": [], "dialogs": [] }]), Some(json!({ "conversation": "conv_one", "position": "a" })));
            team.user("action_item.answer", answer("here", here, json!({ "chosen": [1] }))).unwrap();
            watches(&mut team, &mut other);
            team.user("action_item.answer", answer("here", here, json!({ "chosen": [0], "changes": 1 }))).unwrap();
            here
        } else {
            team.user("action_item.answer", answer("there", there, json!({ "chosen": [0] }))).unwrap();
            if how == "it goes where another waits" {
                team.user("action_item.answer", answer("here", here, json!({ "chosen": [1] }))).unwrap();
                assert_eq!(team.given().len(), 1, "and it doesn't say that it was shown it");
                watches(&mut team, &mut other);
                team.is_at("b");
            } else {
                team.turn(true);
                watches(&mut team, &mut other);
                team.reports(json!([{ "fact": "turn_ended", "how": "finished" }]), Some(json!({ "conversation": "conv_one", "position": "b" })));
            }
            there
        };
        assert_eq!(hears(&mut team, &mut other), Vec::<Value>::new(), "{how}: it has an answer to go on with");
        // It goes on with that, and then it is done.
        team.given();
        team.turn(true);
        let told = team.agent("wait", json!({})).unwrap()["news"].take();
        let item = &told[0]["news"]["item"];
        assert_eq!((&item["rev"], answer_in(item), &told[1]), (&json!(last), "SQLite".into(), &Value::Null), "{how}");
        team.agent("wait", json!({ "seen": told[0]["seq"] })).unwrap();
        assert_eq!(hears(&mut team, &mut other), Vec::<Value>::new(), "{how}: it is at work");
        team.turn(false);
        assert_eq!(hears(&mut team, &mut other), [json!("finished")], "{how}");
    }
}
/// One that is to do it all once more has another conversation, and hasn't asked anything there.
#[test]
fn one_that_begins_anew_has_asked_nothing() {
    let mut team = Team::new();
    team.is_at("a");
    let (open, given) = (asks(&mut team, "open", "Which one?"), asks(&mut team, "given", "Which other?"));
    team.user("action_item.answer", answer("given", given, json!({ "chosen": [0] }))).unwrap();
    assert_eq!(team.given().len(), 1);
    team.desk.does(|cx| activity::again(cx, agent(1), activity::testing::new(1).known, true));
    assert_eq!((team.desk.model()[Mail].items.len(), seen(&team.shown())), (0, vec![]));
    team.begins();
    assert!(asks(&mut team, "open", "Which one?") > open);
    // Where it says first that it is, it asked that.
    team.is_at("b");
    assert_eq!(seen(&own(&mut team)), [of("open", "open")]);
}
/// As long as nobody says that the agent was shown an answer, it can come again: the question is still that one.
#[test]
fn an_answer_is_on_its_way_until_it_was_shown() {
    let mut team = Team::new();
    let rev = asks(&mut team, "database", "Which one?");
    team.user("action_item.answer", answer("database", rev, json!({ "chosen": [0] }))).unwrap();
    assert_eq!(team.given(), [(rev, "SQLite".into())]);
    let (other, change) = (json!({ "item": "database", "question": "Which one now?" }), answer("database", rev, json!({ "chosen": [1], "changes": 1 })));
    for n in 1..ITEMS_MAX {
        asks(&mut team, &format!("q{n}"), "Which one?");
    }
    for again in [false, true] {
        if again {
            let old = team.link.clone();
            team.desk.hangs_up(&old);
            team.link = integration(&mut team.desk, 1, &ABILITIES);
            team.reports(json!([{ "fact": "now", "turn": false, "running": [], "dialogs": [] }]), None);
            assert_eq!(team.given(), [(rev, "SQLite".into())], "it comes once more");
        }
        assert_eq!(code(team.agent("action_item.set", other.clone())), ErrorCode::AlreadyAnswered);
        assert_eq!(code(team.agent("action_item.set", json!({ "item": "more", "question": "And this?" }))), ErrorCode::QueueFull);
        assert_eq!((seen(&team.shown())[0].clone(), team.shown().action_items.unwrap().len()), (of("database", "SQLite"), ITEMS_MAX));
        assert_eq!(code(team.user("action_item.answer", change.clone())), ErrorCode::AlreadyAnswered, "it can have read it");
    }
    team.has_shown();
    assert_eq!(code(team.user("action_item.answer", change)), ErrorCode::AlreadyAnswered, "it has read it");
    assert_eq!((team.told(), seen(&team.shown()).len()), (vec![], ITEMS_MAX - 1), "one answer, and no second one");
    team.agent("action_item.set", other).unwrap();
}
/// What it asks before anybody has said where it is, it asks where it is first said to be: also after another conversation began.
#[test]
fn what_it_asked_before_it_said_where_it_is_was_asked_there() {
    let mut team = Team::new();
    for conversation in ["conv_one", "conv_two"] {
        let is_at = |position: &str| Some(json!({ "conversation": conversation, "position": position }));
        team.reports(json!([]), Some(json!({ "conversation": conversation })));
        team.turn(true);
        let (open, answered) = (asks(&mut team, "open", "Which one?"), asks(&mut team, "answered", "Which other?"));
        team.user("action_item.answer", answer("answered", answered, json!({ "chosen": [0] }))).unwrap();
        team.reports(json!([]), is_at("a"));
        assert_eq!(seen(&team.shown()), [of("open", "open"), of("answered", "SQLite")], "{conversation}");
        team.turn(false);
        assert_eq!(team.told(), [(answered, "SQLite".into())]);
        assert_eq!(asks(&mut team, "open", "Which one?"), open, "the same question");
        team.reports(json!([]), is_at("b"));
        assert_eq!(seen(&team.shown()), []);
        team.reports(json!([]), is_at("a"));
        assert_eq!(seen(&team.shown()), [of("open", "open")]);
    }
}
/// The core says that an answer was sent only once it is stored.
#[test]
fn an_answer_that_cant_be_stored_isnt_given() {
    let mut team = Team::new();
    let rev = asks(&mut team, "one", "Which one?");
    team.desk.there.0.borrow_mut().trouble = Some(Refusal::new(ErrorCode::DiskFull, "The disk is full."));
    assert!(team.user("action_item.answer", answer("one", rev, json!({ "chosen": [0] }))).is_err());
    team.desk.there.0.borrow_mut().trouble = None;
    assert_eq!((team.told(), seen(&team.shown())), (vec![], vec![of("one", "open")]));
}

#[derive(Debug, Clone, Copy)]
enum Do {
    Asks {
        name: u8,
        words: u8,
    },
    Withdraws {
        name: u8,
    },
    /// To the question of this name that the user saw last, or the one before that.
    Answers {
        name: u8,
        old: bool,
    },
    Turn(bool),
    GoesTo(u8),
    /// Its integration says at once that it has shown what it is given, or nothing.
    Says(bool),
    Killed,
}
fn some() -> impl Strategy<Value = Do> {
    prop_oneof![
        3 => (0..2u8, 0..2u8).prop_map(|(name, words)| Do::Asks { name, words }),
        1 => (0..2u8).prop_map(|name| Do::Withdraws { name }),
        4 => (0..2u8, prop::bool::weighted(0.2)).prop_map(|(name, old)| Do::Answers { name, old }),
        2 => any::<bool>().prop_map(Do::Turn),
        2 => (0..2u8).prop_map(Do::GoesTo),
        2 => any::<bool>().prop_map(Do::Says),
        1 => Just(Do::Killed),
    ]
}
/// A question, as a reader of all that is said would write it down.
#[derive(Debug, Clone)]
struct Noted {
    rev: u64,
    name: u8,
    /// `None`: nobody has said yet where the agent is.
    place: Option<u8>,
    words: u8,
    withdrawn: bool,
    /// All answers that were accepted, each by its words.
    answers: Vec<String>,
    /// Somebody was given the last one, and whether they have it still.
    given: bool,
    has: bool,
    /// Those of which it said that it has shown them.
    told: Vec<String>,
}
impl Noted {
    fn is_on_its_way(&self) -> bool {
        self.told.last() != self.answers.last()
    }
}

proptest! {
    #![proptest_config(ProptestConfig { cases: ProptestConfig::default().cases / 32, max_shrink_iters: 2_000, ..ProptestConfig::default() })]
    #[test]
    fn every_order(steps in prop::collection::vec(some(), 1..20)) {
        is_right(steps)?;
    }
}
proptest! {
    #![proptest_config(ProptestConfig { max_shrink_iters: 2_000, ..ProptestConfig::with_cases(1_000) })]
    #[test]
    #[ignore = "the same for long: a thousand orders"]
    fn every_order_for_long(steps in prop::collection::vec(some(), 1..40)) {
        is_right(steps)?;
    }
}
/// Each accepted answer that nobody changed is told where it was asked, until its integration says that it has shown it, and then no more;
/// nothing else ever is; and the user is shown what is still to come. What somebody was given can't be changed.
fn is_right(steps: Vec<Do>) -> Result<(), TestCaseError> {
    let mut team = Team::new();
    let (mut place, mut turn, mut says, mut all, mut n) = (None, false, true, Vec::<Noted>::new(), 0);
    // (at the end it goes everywhere once more, and is idle)
    for step in steps.into_iter().chain([Do::Says(true), Do::Turn(false), Do::GoesTo(0), Do::GoesTo(1), Do::GoesTo(0)]) {
        match step {
            Do::Asks { name, words } => {
                let said = team.agent("action_item.set", json!({ "item": format!("n{name}"), "question": format!("Which one? {words}") }));
                let at = all.iter().position(|it| it.name == name && it.place == place);
                if at.is_some_and(|at| all[at].words != words && all[at].is_on_its_way()) {
                    prop_assert_eq!(code(said), ErrorCode::AlreadyAnswered);
                    continue;
                }
                prop_assert!(said.is_ok(), "{:?}", said);
                let rev = rev_of(&mut team, &format!("n{name}"));
                if let Some(at) = at.filter(|at| all[*at].words == words && !all[*at].withdrawn) {
                    prop_assert_eq!(rev, all[at].rev);
                    continue;
                }
                prop_assert!(all.iter().all(|it| it.rev < rev), "a revision that there was");
                at.into_iter().for_each(|at| _ = all.remove(at));
                all.push(Noted { rev, name, place, words, withdrawn: false, answers: vec![], given: false, has: false, told: vec![] });
            }
            Do::Withdraws { name } => {
                let said = team.agent("action_item.withdraw", json!({ "item": format!("n{name}") }));
                match all.iter_mut().find(|it| it.name == name && it.place == place) {
                    None => prop_assert_eq!(code(said), ErrorCode::NotFound),
                    Some(it) if !it.answers.is_empty() => prop_assert_eq!(code(said), ErrorCode::AlreadyAnswered),
                    Some(it) => it.withdrawn = said.is_ok(),
                }
            }
            Do::Answers { name, old } => {
                let Some(it) = all.iter_mut().rev().filter(|it| it.name == name).nth(usize::from(old)) else { continue };
                n += 1;
                let text = format!("answer {n}");
                let changes = Some(it.answers.len()).filter(|n| *n > 0);
                let said = team.user("action_item.answer", answer(&format!("n{name}"), it.rev, json!({ "text": text, "changes": changes })));
                let why = if it.withdrawn { Some(ErrorCode::Stale) } else { it.given.then_some(ErrorCode::AlreadyAnswered) };
                prop_assert_eq!(said.err().map(|it| it.code()), why);
                it.answers.extend(why.is_none().then_some(text));
            }
            Do::Turn(begins) => {
                team.turn(begins);
                turn = begins;
            }
            Do::GoesTo(to) => {
                team.is_at(&format!("p{to}"));
                let (from, to) = (place.replace(to), Some(to));
                all.iter_mut().for_each(|it| (it.place, it.has) = (it.place.or(to), it.has && (from.is_none() || from == to)));
            }
            Do::Says(at_once) => says = at_once,
            Do::Killed => {
                team.again(Ends::Killed);
                turn = false;
            }
        }
        for (rev, text) in if says { team.told() } else { team.given() } {
            let it = all.iter_mut().find(|it| it.rev == rev);
            let it = it.ok_or_else(|| TestCaseError::fail("an answer to a question that isn't there any more"))?;
            let text = text.trim_start_matches(" + ").trim_matches('"').to_string();
            prop_assert!(!turn && it.place == place && !it.told.contains(&text) && it.answers.last() == Some(&text), "{:?} is told {:?}", it, text);
            (it.given, it.has) = (true, true);
        }
        if says {
            team.has_shown();
            all.iter_mut().filter(|it| it.has && it.is_on_its_way()).for_each(|it| it.told.extend(it.answers.last().cloned()));
        }
        let late = all.iter().find(|it| !turn && it.place == place && it.is_on_its_way() && !it.has);
        prop_assert!(late.is_none(), "{:?} waits for nothing", late);
        let mut wants: Vec<_> = all.iter().filter(|it| it.is_on_its_way() || it.answers.is_empty() && !it.withdrawn && it.place == place).map(|it| it.rev).collect();
        wants.sort_unstable();
        let shown: Vec<_> = team.shown().action_items.into_iter().flatten().map(|it| it.rev.get()).collect();
        prop_assert_eq!(&shown, &wants);
        // It finds those itself that are of the place where it is, and no other.
        wants.retain(|rev| all.iter().any(|it| it.rev == *rev && it.place == place));
        let found: Vec<_> = own(&mut team).action_items.into_iter().flatten().map(|it| it.rev.get()).collect();
        prop_assert_eq!(found, wants);
    }
    Ok(())
}
