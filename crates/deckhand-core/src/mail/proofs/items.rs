//! **An answer reaches whoever asked, once, where they asked it, and nobody else.** Beside a few orders by hand, many made-up ones against
//! a list that a reader keeps (`every_order`).

use deckhand_protocol::plugin::PluginCapability;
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
    Killed,
}
fn some() -> impl Strategy<Value = Do> {
    prop_oneof![
        3 => (0..2u8, 0..2u8).prop_map(|(name, words)| Do::Asks { name, words }),
        1 => (0..2u8).prop_map(|name| Do::Withdraws { name }),
        4 => (0..2u8, prop::bool::weighted(0.2)).prop_map(|(name, old)| Do::Answers { name, old }),
        2 => any::<bool>().prop_map(Do::Turn),
        2 => (0..2u8).prop_map(Do::GoesTo),
        1 => Just(Do::Killed),
    ]
}
/// A question, as a reader of all that is said would write it down.
#[derive(Debug, Clone)]
struct Noted {
    rev: u64,
    name: u8,
    place: u8,
    words: u8,
    withdrawn: bool,
    /// All answers that were accepted, each by its words.
    answers: Vec<String>,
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
/// Each accepted answer that nobody changed is told once, where it was asked; nothing else ever is; and the user is shown what is still to
/// come.
fn is_right(steps: Vec<Do>) -> Result<(), TestCaseError> {
    let mut team = Team::new();
    team.is_at("p0");
    let (mut place, mut turn, mut all, mut n) = (0, false, Vec::<Noted>::new(), 0);
    // (at the end it goes everywhere once more, and is idle)
    for step in steps.into_iter().chain([Do::Turn(false), Do::GoesTo(0), Do::GoesTo(1), Do::GoesTo(0)]) {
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
                all.push(Noted { rev, name, place, words, withdrawn: false, answers: vec![], told: vec![] });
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
                prop_assert_eq!(said.err().map(|it| it.code()), it.withdrawn.then_some(ErrorCode::Stale));
                it.answers.extend((!it.withdrawn).then_some(text));
            }
            Do::Turn(begins) => {
                team.turn(begins);
                turn = begins;
            }
            Do::GoesTo(to) => {
                team.is_at(&format!("p{to}"));
                place = to;
            }
            Do::Killed => {
                team.again(Ends::Killed);
                turn = false;
            }
        }
        for (rev, text) in team.told() {
            let it = all.iter_mut().find(|it| it.rev == rev);
            let it = it.ok_or_else(|| TestCaseError::fail("an answer to a question that isn't there any more"))?;
            let text = text.trim_start_matches(" + ").trim_matches('"').to_string();
            prop_assert!(!turn && it.place == place && !it.told.contains(&text) && it.answers.last() == Some(&text), "{:?} is told {:?}", it, text);
            it.told.push(text);
        }
        let late = all.iter().find(|it| !turn && it.place == place && it.is_on_its_way());
        prop_assert!(late.is_none(), "{:?} waits for nothing", late);
        let mut wants: Vec<_> = all.iter().filter(|it| it.is_on_its_way() || it.answers.is_empty() && !it.withdrawn && it.place == place).map(|it| it.rev).collect();
        wants.sort_unstable();
        let shown: Vec<_> = team.shown().action_items.into_iter().flatten().map(|it| it.rev.get()).collect();
        prop_assert_eq!(shown, wants);
    }
    Ok(())
}
