//! What is stored and wrong is put right when a core starts. No tab is lost, and what is right stays as it is.

use serde_json::{Value, json};

use super::*;

type Store = std::collections::BTreeMap<(String, String), String>;
/// But for the engine's own row, in which it counts its starts.
fn store(desk: &Desk) -> Store {
    let rows = desk.there.0.borrow().store.clone();
    rows.into_iter().filter(|((table, _), _)| table != "store").collect()
}
fn puts_back(desk: &Desk, rows: &Store) {
    let mut world = desk.there.0.borrow_mut();
    world.store.retain(|(table, _), _| table == "store");
    world.store.extend(rows.clone());
}
fn row(desk: &Desk, table: &str, key: &str) -> Value {
    serde_json::from_str(&store(desk)[&(table.to_string(), format!("\"{key}\""))]).unwrap()
}
fn puts(desk: &Desk, table: &str, key: &str, row: &Value) {
    desk.there.0.borrow_mut().store.insert((table.into(), format!("\"{key}\"")), row.to_string());
}

/// Two sessions. The first has four tabs on its main side, in three panes, and two files in two.
fn two_sessions() -> (Desk, SessionId) {
    let mut desk = Desk::new();
    let mut first = None;
    desk.does(|cx| {
        let session = opens(cx, [1, 2, 3, 4]);
        first = Some(session);
        let pane = |cx: &Cx<'_>, of| cx.model[Sessions].layout(session).unwrap().pane_of(tab(of)).unwrap();
        for (id, at) in [(3, Direction::Right), (4, Direction::Down)] {
            let to = To::Edge { pane: pane(cx, 1), at };
            change(cx, session, Change::Move { tab: tab(id), to, front: Front::Keys }).unwrap();
        }
        for id in [5, 6] {
            let row = a_tab(session, Kind::Doc, false);
            change(cx, session, Change::New { tab: tab(id), row, to: To::Side(Side::Files), front: Front::Shown, preview: id == 6 }).unwrap();
        }
        let files = pane(cx, 5);
        change(cx, session, Change::Move { tab: tab(6), to: To::Edge { pane: files, at: Direction::Left }, front: Front::Shown }).unwrap();
        opens(cx, [7, 8]);
    });
    (desk, first.unwrap())
}

/// Every way to break one place of a row: it is gone, it is there twice, it has changed places with the next one, or something
/// else is there.
fn broken(row: &Value) -> Vec<(String, Value)> {
    fn places(at: &Value, path: String, all: &mut Vec<String>) {
        match at {
            Value::Object(fields) => fields.iter().for_each(|(name, it)| places(it, format!("{path}/{name}"), all)),
            Value::Array(items) => items.iter().enumerate().for_each(|(index, it)| places(it, format!("{path}/{index}"), all)),
            _ => {}
        }
        all.push(path);
    }
    let mut all = vec![];
    places(row, String::new(), &mut all);
    all.retain(|path| !path.is_empty());

    let ids = ["x", "tab_1", "tab_3", "tab_6", "tab_7", "tab_99", "pane_1", "pane_2", "pane_4", "pane_6", "pane_99", "split_1", "split_99"].map(|id| json!(id));
    let numbers = [0, 1, 500, 950, 951, 1000, 65535, 65536].map(|number| json!(number));
    let others = |it: &Value| match it {
        Value::String(_) | Value::Null => [&ids[..], &[json!(null), json!(7)]].concat(),
        Value::Number(_) => [&numbers[..], &[json!(null), json!("7"), json!(-1), json!(0.5)]].concat(),
        Value::Bool(it) => vec![json!(!it), json!(null), json!(0)],
        _ => vec![json!([]), json!({}), json!(null), json!("x")],
    };
    let mut broken = vec![];
    for path in all {
        let (parent, name) = path.rsplit_once('/').unwrap();
        let mut with = |what: String, change: &dyn Fn(&mut Value)| {
            let mut copy = row.clone();
            change(copy.pointer_mut(parent).unwrap());
            if copy != *row {
                broken.push((format!("{path} {what}"), copy));
            }
        };
        match row.pointer(parent).unwrap() {
            Value::Array(items) => {
                let at: usize = name.parse().unwrap();
                with("is gone".into(), &|items| drop(items.as_array_mut().unwrap().remove(at)));
                with("is there twice".into(), &|parent| parent.as_array_mut().unwrap().insert(at, items[at].clone()));
                if at + 1 < items.len() {
                    with("has changed places".into(), &|items| items.as_array_mut().unwrap().swap(at, at + 1));
                }
            }
            _ => with("is gone".into(), &|fields| drop(fields.as_object_mut().unwrap().remove(name))),
        }
        for other in others(row.pointer(&path).unwrap()) {
            with(format!("is {other}"), &|parent| match parent {
                Value::Array(items) => items[name.parse::<usize>().unwrap()] = other.clone(),
                parent => parent[name] = other.clone(),
            });
        }
    }
    broken
}

/// Each field of a session is broken in every way, one at a time. (`check` looks at all that has to hold, after each start.)
#[test]
fn whatever_is_broken_no_tab_is_lost() {
    let (mut desk, session) = two_sessions();
    let right = store(&desk);
    let key = session.to_string();
    let (mut mended, mut unread, mut as_it_was) = (0, 0, 0);
    for (what, wrong) in broken(&row(&desk, "sessions", &key)) {
        puts(&desk, "sessions", &key, &wrong);
        desk.restart(Ends::Killed);
        let sessions = &desk.model()[Sessions];
        assert_eq!(sessions.tabs.iter().map(|(id, _)| id.local.get()).collect::<Vec<_>>(), [1, 2, 3, 4, 5, 6, 7, 8], "{what}");
        let now = store(&desk);
        match sessions.session(session) {
            Err(_) => {
                unread += 1;
                assert_eq!(row(&desk, "sessions", &key), wrong, "{what}: a row that can't be read is left as it is");
            }
            Ok(_) => {
                let layout = sessions.layout(session).unwrap();
                let strips: BTreeSet<_> = layout.panes().flat_map(|pane| layout.strip(pane)).map(|tab| tab.local.get()).collect();
                assert_eq!(strips, BTreeSet::from([1, 2, 3, 4, 5, 6]), "{what}");
                // (what was only left out, and means the same, isn't written)
                if row(&desk, "sessions", &key) == wrong { as_it_was += 1 } else { mended += 1 }
            }
        }
        // once more, and nothing is written
        desk.restart(Ends::Killed);
        assert_eq!(store(&desk), now, "{what}: it is put right again and again");
        puts_back(&desk, &right);
    }
    println!("{mended} put right, {unread} that can't be read, {as_it_was} that are right as well");
    assert!(mended > 100 && unread > 100 && as_it_was > 20, "{mended} {unread} {as_it_was}");
}

/// Each field of both sessions and of all their tabs, and two of them at once. No tab is anywhere twice, each that can be read is in
/// its session, a row that can't be read is as it was, and once more changes nothing. And whatever became of it, a pane can be split.
#[test]
fn whatever_two_things_are_broken_no_tab_is_lost() {
    use proptest::prelude::*;
    use proptest::sample::Index;
    let (desk, _) = two_sessions();
    let right = store(&desk);
    let desk = std::cell::RefCell::new(desk);
    // (as often in one of the two sessions as in one of the eight tabs)
    let keys = |of: &str| right.keys().filter(|(table, _)| table == of).cloned().collect::<Vec<_>>();
    let keys: Vec<_> = (0..4).flat_map(|_| keys("sessions")).chain(keys("tabs")).collect();
    let breaks = |rows: &mut Store, (key, how): (Index, Index)| {
        let key = key.get(&keys);
        let all = broken(&serde_json::from_str(&rows[key]).unwrap());
        let (what, wrong) = &all[how.index(all.len())];
        rows.insert(key.clone(), wrong.to_string());
        format!("{}: {what}", key.1)
    };
    proptest!(ProptestConfig { failure_persistence: None, ..ProptestConfig::with_cases(150) }, |(one in any::<(Index, Index)>(), other in any::<(Index, Index)>())| {
        let mut desk = desk.borrow_mut();
        let mut rows = right.clone();
        let what = [one, other].map(|it| breaks(&mut rows, it));
        puts_back(&desk, &rows);
        desk.restart(Ends::Killed);
        let (now, sessions) = (store(&desk), &desk.model()[Sessions]);
        // (what is in no pane twice, and in one that shows it, `check` has looked at)
        prop_assert_eq!(sessions.tabs.iter().count() + sessions.tabs.unread().count(), 8, "{:?}", &what);
        let tables = [("sessions", sessions.sessions.unread().map(|id| id.to_string()).collect::<Vec<_>>()), ("tabs", sessions.tabs.unread().map(|id| id.to_string()).collect())];
        for key in tables.iter().flat_map(|(table, keys)| keys.iter().map(move |key| (table.to_string(), format!("\"{key}\"")))) {
            prop_assert_eq!(&now[&key], &rows[&key], "{:?}", &what);
        }
        desk.restart(Ends::Killed);
        prop_assert_eq!(&store(&desk), &now, "{:?}: once more", &what);

        let layouts: Vec<_> = desk.model()[Sessions].sessions.iter().map(|(id, _)| (*id, desk.model()[Sessions].layout(*id).unwrap().into_owned())).collect();
        for (session, layout) in layouts {
            let Some((id, pane)) = layout.panes().filter(|pane| layout.strip(*pane).count() > 1).find_map(|pane| Some((layout.strip(pane).last()?, pane))) else { continue };
            desk.does(|cx| change(cx, session, Change::Move { tab: id, to: To::Edge { pane, at: Direction::Right }, front: Front::Keys }).unwrap());
        }
        puts_back(&desk, &right);
        desk.restart(Ends::Killed);
    });
}

/// A pane that has only such tabs isn't drawn, and nothing counts it. Whoever can read them finds it where it was.
#[test]
fn a_pane_with_nothing_that_can_be_read_is_kept_and_not_drawn() {
    let (mut desk, session) = two_sessions();
    let saved: Vec<_> = ["tab_3", "tab_6"].map(|key| (key, row(&desk, "tabs", key))).into();
    let before = store(&desk);
    let (one, three) = (pane_of(&desk, 1), pane_of(&desk, 3));
    for (key, saved) in &saved {
        let mut newer = saved.clone();
        newer["kind"] = json!("hologram");
        puts(&desk, "tabs", key, &newer);
    }
    desk.restart(Ends::Killed);
    assert!(store(&desk).iter().filter(|((table, _), _)| table == "sessions").all(|(key, row)| &before[key] == row), "nothing is wrong with it");
    let mut window = looks(&mut desk);
    assert_eq!(drawn(&mut desk, &mut window, session), "down(500 [1 2*] @[4*]) / @[5*]");
    assert_eq!(window.views.views().tabs.as_ref().unwrap().0.len(), 6);

    use deckhand_protocol::command::{
        Command,
        desk::{PaneClose, PaneEqualize, PaneFocus, PaneZoom, TabFocus, TabMove},
    };
    let mut says = |desk: &mut Desk, command: Command, told: Heard, should: &str| {
        let text = format!("{command:?}");
        desk.asks(&mut window, command);
        assert_eq!((desk.answer(&mut window), drawn(desk, &mut window, session).as_str()), (told, should), "{text}");
    };
    let refused = |code| Heard::Refused(code);
    let now = "down(500 [1 2*] @[4*]) / @[5*]";
    says(&mut desk, TabFocus { tab: tab(3) }.into(), refused(ErrorCode::NotFound), now);
    says(&mut desk, PaneFocus { pane: Some(three), step: None }.into(), refused(ErrorCode::NotFound), now);
    says(&mut desk, PaneClose { pane: three }.into(), refused(ErrorCode::NotFound), now);
    // The two that are there share what there is, and one that has nothing beside it covers nothing.
    let split = split_of(&desk, session);
    says(&mut desk, deckhand_protocol::command::desk::PaneResize { split, per_mille: 700 }.into(), Heard::Done, "down(700 [1 2*] @[4*]) / @[5*]");
    says(&mut desk, PaneEqualize { session: Some(session) }.into(), Heard::Done, now);
    let five = pane_of(&desk, 5);
    says(&mut desk, PaneZoom { pane: Some(five), zoom: Some(true) }.into(), refused(ErrorCode::NotNow), now);
    says(&mut desk, TabMove { tab: tab(4), pane: one, index: Some(1) }.into(), Heard::Done, "@[1 4* 2] / @[5*]");
    // It can't close as a whole: something would go that nobody here can say anything about.
    let all = Closes { tabs: [1, 2, 4, 5].map(tab).to_vec(), session: Some(session), comments: None, after: Default::default() };
    desk.does(|cx| assert_eq!(change(cx, session, Change::Close(all)).unwrap_err().code(), ErrorCode::CoreOutdated));

    writes_nothing(&mut desk, |desk| desk.restart(Ends::Killed));
    saved.iter().for_each(|(key, saved)| puts(&desk, "tabs", key, saved));
    desk.restart(Ends::Killed);
    let mut window = looks(&mut desk);
    assert_eq!(drawn(&mut desk, &mut window, session), "across(500 @[1 4* 2] [3*]) / across(500 [6*] @[5*])");
}
/// The first split of its main side.
fn split_of(desk: &Desk, session: SessionId) -> SplitId {
    desk.model()[Sessions].layout(session).unwrap().tree(Side::Main).unwrap().split_ids().next().unwrap()
}

#[test]
fn what_is_right_is_not_written_again() {
    let (mut desk, session) = two_sessions();
    let mut window = looks(&mut desk);
    let (before, picture) = (store(&desk), drawn(&mut desk, &mut window, session));
    assert_eq!(picture, "across(500 down(500 [1 2*] @[4*]) [3*]) / across(500 [6*] @[5*])");
    writes_nothing(&mut desk, |desk| desk.restart(Ends::Killed));
    assert_eq!(store(&desk), before);
    let mut window = looks(&mut desk);
    assert_eq!(drawn(&mut desk, &mut window, session), picture, "and it looks the same");
}

/// v1's cases, and what it made of each of them.
#[test]
fn it_is_put_right_as_the_user_left_it() {
    let (mut desk, session) = two_sessions();
    let (right, key) = (store(&desk), session.to_string());
    let base = row(&desk, "sessions", &key);
    let pane = |id| pane_of(&desk, id).to_string();
    let (one, three, four, five, six) = (pane(1), pane(3), pane(4), pane(5), pane(6));
    let tabs = |changed: &[(usize, &str, Value)]| {
        let mut row = base.clone();
        changed.iter().for_each(|(at, field, value)| row["layout"]["tabs"][*at][*field] = value.clone());
        row
    };
    let with = |path: &str, value: Value| {
        let mut row = base.clone();
        *row.pointer_mut(path).unwrap() = value;
        row
    };
    let mut stays_second = base.clone();
    stays_second["layout"]["tabs"].as_array_mut().unwrap().swap(0, 1);
    let mut nothing_known = with("/layout/tabs", json!([]));
    nothing_known["shown"].as_array_mut().unwrap().iter_mut().for_each(|it| it["tab"] = json!(null));
    let shows = |pane: &str, tab: Value| {
        let mut row = base.clone();
        row["shown"].as_array_mut().unwrap().iter_mut().filter(|it| it["pane"] == json!(pane)).for_each(|it| it["tab"] = tab.clone());
        row
    };
    let files = " / across(500 [6*] @[5*])";
    let main = |text: &str| format!("{text}{files}");
    let cases = [
        // A tab whose pane isn't there goes to the one that shows it, or else where the keyboard was. So does one that nobody has
        // written down, on the side of its kind.
        ("no such pane, and one shows it", tabs(&[(2, "pane", json!("pane_99"))]), main("across(500 down(500 [1 2*] @[4*]) [3*])")),
        ("no such pane", tabs(&[(0, "pane", json!("pane_99"))]), main("across(500 down(500 [2*] @[1 4*]) [3*])")),
        ("not written down", with("/layout/tabs", json!([base["layout"]["tabs"][0], base["layout"]["tabs"][3]])), main("across(500 down(500 [1 2*] @[4*]) [3*])")),
        ("nothing written down", with("/layout/tabs", json!([])), main("across(500 down(500 [2*] @[1 4*]) [3*])")),
        ("nor what was shown", nothing_known, "@[1* 2 3 4] / @[5* 6]".into()),
        // Where the keyboard was is settled before a pane without tabs goes: here that one has it, and gets the tab.
        ("the keyboard's pane is empty", tabs(&[(3, "pane", json!("pane_99"))]), main("across(500 down(500 [1 2*] @[4*]) [3*])")),
        ("a pane without tabs", tabs(&[(3, "pane", json!(one))]), main("across(500 [1 2* 4] @[3*])")),
        // What isn't a tree becomes one pane with all of its tabs, and it shows what the user had in front.
        ("a split lacks its second", with("/layout/main", json!([{"split": {"id": "split_1", "side_by_side": true, "per_mille": 500}}, {"pane": {"id": one}}])), main("@[1 2 3 4*]")),
        ("one pane twice", with("/layout/main/4", base["layout"]["main"][2].clone()), main("down(500 [1 2*] @[3 4*])")),
        ("no panes", with("/layout/main", json!([])), main("@[1 2 3 4*]")),
        ("one that is a file's, too", with("/layout/files/1/pane/id", json!(four)), "across(500 down(500 [1 2*] @[4*]) [3*]) / @[5* 6]".into()),
        // A share is one that can be.
        ("too much", with("/layout/main/0/split/per_mille", json!(1700)), main("across(950 down(500 [1 2*] @[4*]) [3*])")),
        ("nothing", with("/layout/main/0/split/per_mille", json!(0)), main("across(50 down(500 [1 2*] @[4*]) [3*])")),
        // A pane that shows what it hasn't got shows its first.
        ("another pane's tab", shows(&one, json!("tab_3")), main("across(500 down(500 [1* 2] @[4*]) [3*])")),
        ("no tab", shows(&one, json!(null)), main("across(500 down(500 [1* 2] @[4*]) [3*])")),
        // Whoever had the keyboard isn't there: the one that had it before, or the first.
        ("nobody had it", with("/shown", json!([])), "across(500 down(500 @[1* 2] [4*]) [3*]) / across(500 @[6*] [5*])".into()),
        (
            "no such pane had it",
            with("/shown", json!([&five, &six, &one, &three, "pane_99"].map(|pane| json!({ "pane": pane })))),
            "across(500 down(500 [1* 2] [4*]) @[3*]) / across(500 @[6*] [5*])".into(),
        ),
        // Atlas has no side for files.
        ("it is Atlas's", with("/atlas", json!(true)), "across(500 down(500 [1 2*] @[4* 5 6]) [3*])".into()),
        // What stays comes first.
        ("one that goes is before one that stays", stays_second, main("across(500 down(500 [1 2*] @[4*]) [3*])")),
    ];
    for (what, wrong, should) in cases {
        puts(&desk, "sessions", &key, &wrong);
        desk.restart(Ends::Killed);
        let mut window = looks(&mut desk);
        let now = drawn(&mut desk, &mut window, session);
        assert_eq!(now, should, "{what}");
        puts_back(&desk, &right);
    }

    // Without its session a tab gets one, and what is right of another session stays.
    desk.there.0.borrow_mut().store.remove(&("sessions".into(), format!("\"{key}\"")));
    desk.restart(Ends::Killed);
    let mut window = looks(&mut desk);
    assert_eq!(drawn(&mut desk, &mut window, session), "@[1* 2 3 4] / @[5* 6]");
}

#[test]
fn a_repaired_pane_never_gets_the_number_of_the_next_one() {
    let (mut desk, _) = two_sessions();
    let session = desk.model()[Sessions].tab(tab(7)).unwrap().session;
    let key = session.to_string();
    let next = row(&desk, "ids", "pane_").as_u64().unwrap() + 1;
    let mut wrong = row(&desk, "sessions", &key);
    wrong["layout"]["main"][0]["pane"]["id"] = json!(format!("pane_{next}"));
    puts(&desk, "sessions", &key, &wrong);
    desk.restart(Ends::Killed);

    let mut window = looks(&mut desk);
    let pane = pane_of(&desk, 7);
    desk.asks(
        &mut window,
        deckhand_protocol::command::desk::PaneSplit { pane: Some(pane), direction: Direction::Right, content: deckhand_protocol::command::desk::PaneContent::Move(tab(8)), focus: None },
    );
    assert_eq!(desk.answer(&mut window), Heard::Done);
    assert_ne!(pane_of(&desk, 7), pane_of(&desk, 8));
}

#[test]
fn two_sessions_cannot_own_the_same_pane_after_repair() {
    let (mut desk, first) = two_sessions();
    let second = desk.model()[Sessions].tab(tab(7)).unwrap().session;
    let mut wrong = row(&desk, "sessions", &second.to_string());
    wrong["layout"]["main"][0]["pane"]["id"] = json!(pane_of(&desk, 1));
    puts(&desk, "sessions", &second.to_string(), &wrong);
    desk.restart(Ends::Killed);
    for (id, session) in [(1, first), (7, second)] {
        assert_eq!(desk.model()[Sessions].with_pane(pane_of(&desk, id)), Ok(session));
    }
}

#[test]
fn a_tab_that_this_core_cannot_read_keeps_its_place_and_protection() {
    let (mut desk, first) = two_sessions();
    let key = first.to_string();
    let layout = row(&desk, "sessions", &key);
    let saved = row(&desk, "tabs", "tab_1");
    let mut newer = saved.clone();
    newer["child"] = json!({"new_kind": 42});
    puts(&desk, "tabs", "tab_1", &newer);
    desk.restart(Ends::Killed);
    assert_eq!(row(&desk, "tabs", "tab_1"), newer);
    puts(&desk, "tabs", "tab_1", &saved);
    desk.restart(Ends::Killed);
    assert_eq!(row(&desk, "sessions", &key), layout);
}

#[test]
fn a_session_that_cannot_be_read_shows_none_of_its_tabs() {
    let (mut desk, first) = two_sessions();
    let key = first.to_string();
    let mut newer = row(&desk, "sessions", &key);
    newer["layout"] = json!("a later layout");
    puts(&desk, "sessions", &key, &newer);
    desk.restart(Ends::Killed);
    let window = looks(&mut desk);
    let views = window.views.views();
    assert!(!views.panes.as_ref().unwrap().0.contains_key(&first));
    assert!(views.tabs.as_ref().unwrap().0.values().all(|it| it.session != first));
    assert_eq!([1, 7].map(|id| desk.model()[Sessions].tab(tab(id)).is_ok()), [false, true], "nor is one reached by its id");
    assert_eq!(row(&desk, "sessions", &key), newer);
}

#[test]
fn a_file_whose_place_is_lost_goes_to_the_focused_files_pane() {
    let (mut desk, session) = two_sessions();
    let mut window = looks(&mut desk);
    desk.asks(&mut window, deckhand_protocol::command::desk::TabFocus { tab: tab(5) });
    assert_eq!(desk.answer(&mut window), Heard::Done);
    let before = drawn(&mut desk, &mut window, session);
    let key = session.to_string();
    let mut wrong = row(&desk, "sessions", &key);
    let member = wrong["layout"]["tabs"].as_array_mut().unwrap().iter_mut().find(|member| member["tab"] == json!("tab_5")).unwrap();
    member["pane"] = json!("pane_99");
    puts(&desk, "sessions", &key, &wrong);
    desk.restart(Ends::Killed);
    let mut window = looks(&mut desk);
    assert_eq!(drawn(&mut desk, &mut window, session), before);
    assert_eq!(desk.model()[Sessions].sight(session, Viewer::Window).unwrap().in_front(), Some(tab(5)));
}

#[test]
fn losing_the_main_tabs_place_does_not_let_it_close() {
    use deckhand_protocol::command::desk::TabClose;

    let (mut desk, session) = two_sessions();
    let key = session.to_string();
    let mut wrong = row(&desk, "sessions", &key);
    wrong["layout"]["tabs"].as_array_mut().unwrap().retain(|member| member["tab"] != json!("tab_1"));
    puts(&desk, "sessions", &key, &wrong);
    desk.restart(Ends::Killed);
    let mut window = looks(&mut desk);
    let before = drawn(&mut desk, &mut window, session);
    desk.asks(&mut window, TabClose { tab: tab(1), comments: None, unsaved: None });
    assert_eq!(desk.answer(&mut window), Heard::Refused(ErrorCode::NotNow));
    assert_eq!(drawn(&mut desk, &mut window, session), before);
}

#[test]
fn a_stored_divider_is_never_addressable_in_two_sessions() {
    let (mut desk, first) = two_sessions();
    let second = desk.model()[Sessions].tab(tab(7)).unwrap().session;
    let pane = pane_of(&desk, 7);
    desk.does(|cx| {
        change(cx, second, Change::Move { tab: tab(8), to: To::Edge { pane, at: Direction::Right }, front: Front::Keys }).unwrap();
    });
    let key = first.to_string();
    let mut wrong = row(&desk, "sessions", &key);
    let other = row(&desk, "sessions", &second.to_string());
    wrong["layout"]["main"][0]["split"]["id"] = other["layout"]["main"][0]["split"]["id"].clone();
    puts(&desk, "sessions", &key, &wrong);
    desk.restart(Ends::Killed);
    let mut window = looks(&mut desk);
    let before = drawn(&mut desk, &mut window, first);
    let second_before = drawn(&mut desk, &mut window, second);
    let panes = &window.views.views().panes.as_ref().unwrap().0;
    let divider = |id: SessionId| match &panes[&id].main.nodes[0] {
        PaneNode::Split(split) => split.split,
        _ => panic!("both sessions had a split"),
    };
    let split = divider(second);
    assert_ne!(divider(first), split);
    desk.asks(&mut window, deckhand_protocol::command::desk::PaneResize { split, per_mille: 700 });
    assert_eq!(desk.answer(&mut window), Heard::Done);
    assert_eq!(drawn(&mut desk, &mut window, first), before);
    assert_ne!(drawn(&mut desk, &mut window, second), second_before);
}

/// Its pane isn't drawn any more then, and is there for whoever can read it, with what it has now.
#[test]
fn joining_a_visible_strip_leaves_an_unreadable_tab_in_its_pane() {
    use deckhand_protocol::command::desk::PaneClose;

    let (mut desk, session) = two_sessions();
    let original = pane_of(&desk, 1);
    let saved = row(&desk, "tabs", "tab_1");
    let mut newer = saved.clone();
    newer["kind"] = json!("hologram");
    puts(&desk, "tabs", "tab_1", &newer);
    desk.restart(Ends::Killed);

    let mut window = looks(&mut desk);
    assert_eq!(pane_of(&desk, 2), original);
    desk.asks(&mut window, PaneClose { pane: original });
    assert_eq!(desk.answer(&mut window), Heard::Done);
    assert_ne!(pane_of(&desk, 2), original);
    assert!(desk.model()[Sessions].tab(tab(1)).is_err());
    assert!(!desk.model()[Sessions].layout(session).unwrap().panes().any(|pane| pane == original));
    writes_nothing(&mut desk, |desk| desk.restart(Ends::Killed));

    puts(&desk, "tabs", "tab_1", &saved);
    writes_nothing(&mut desk, |desk| desk.restart(Ends::Killed));
    assert_eq!(pane_of(&desk, 1), original);
    assert_eq!(desk.model()[Sessions].sight(session, Viewer::Window).unwrap().shows(original), Some(tab(1)));
}

#[test]
fn an_unreadable_tabs_number_is_still_taken() {
    let (mut desk, _) = two_sessions();
    let other = desk.model()[Sessions].tab(tab(7)).unwrap().session;
    let mut newer = row(&desk, "tabs", "tab_1");
    newer["kind"] = json!("hologram");
    puts(&desk, "tabs", "tab_1", &newer);
    desk.restart(Ends::Killed);

    let pane = pane_of(&desk, 7);
    let before = store(&desk);
    let mut rejected = false;
    desk.does(|cx| {
        let to = To::Edge { pane, at: Direction::Right };
        let new = Change::New { tab: tab(1), row: a_tab(other, Kind::Shell, false), to, front: Front::Behind, preview: false };
        rejected = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| change(cx, other, new))).is_err();
    });
    assert!(rejected, "a number that is taken is a caller's mistake");
    assert_eq!(store(&desk), before);
}

/// Without the last number that was given out nothing can be put right, and nothing new can be named.
#[test]
fn an_unreadable_count_ends_the_start_before_anything_is_written() {
    let (desk, session) = two_sessions();
    let key = session.to_string();
    let mut wrong = row(&desk, "sessions", &key);
    wrong["layout"]["tabs"][0]["pane"] = json!("pane_99");
    puts(&desk, "sessions", &key, &wrong);
    puts(&desk, "ids", "pane_", &json!({"next": 7}));

    let before = desk.there.0.borrow().store.clone();
    let why = crate::engine::testing::start(&desk.there).err().expect("nobody knows which numbers are free");
    assert!(why.contains("pane_"), "{why}");
    assert_eq!(desk.there.0.borrow().store, before);
}

/// Whoever runs in such a tab is in its session all the same, and closes nothing of it.
#[test]
fn a_script_in_an_unreadable_tab_is_still_in_its_session() {
    use crate::engine::{testing::for_script, tokens::Token};
    use deckhand_protocol::command::desk::TabClose;

    let (mut desk, session) = two_sessions();
    let mut newer = row(&desk, "tabs", "tab_1");
    newer["kind"] = json!("hologram");
    puts(&desk, "tabs", "tab_1", &newer);
    desk.restart(Ends::Killed);
    let mut script = desk.program(Token { tab: Some(tab(1)), ..for_script() });
    let mut closes = |id| {
        desk.asks(&mut script, TabClose { tab: tab(id), comments: None, unsaved: None });
        desk.answer(&mut script)
    };
    assert_eq!([closes(2), closes(8)], [Heard::Refused(ErrorCode::UserOnly), Heard::Done]);
    assert!(desk.model()[Sessions].layout(session).unwrap().member(tab(2)).is_some());
}

#[test]
fn a_folder_is_not_a_session_even_before_its_first_tab_and_repairs_to_files() {
    let mut desk = Desk::new();
    let folder = OpenIn { folder: crate::model::place::Place::new("/w/loose").unwrap(), project: None, alone: true };
    let session = desk.tries(|cx| Ok(files_session(cx, folder))).unwrap();
    let empty_is_folder = sidebar::is_only_a_folder(desk.model(), session);
    desk.does(|cx| opens_one(cx, session, 1, a_tab(session, Kind::Doc, false), Front::Keys));
    let key = session.to_string();
    let mut wrong = row(&desk, "sessions", &key);
    wrong["layout"]["tabs"][0]["pane"] = wrong["layout"]["main"][0]["pane"]["id"].clone();
    puts(&desk, "sessions", &key, &wrong);
    desk.restart(Ends::Killed);
    let layout = desk.model()[Sessions].layout(session).unwrap();
    assert_eq!(layout.side_of(layout.pane_of(tab(1)).unwrap()), Some(Side::Files));
    assert!(empty_is_folder && sidebar::is_only_a_folder(desk.model(), session));
}
