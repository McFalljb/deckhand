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
        let pane = |cx: &Cx<'_>| cx.model.sessions.session(session).unwrap().layout().pane_of(tab(1)).unwrap();
        for (id, at) in [(3, Direction::Right), (4, Direction::Down)] {
            let to = To::Edge { pane: pane(cx), at };
            change(cx, session, Change::Move { tab: tab(id), to, front: Front::Keys }).unwrap();
        }
        for id in [5, 6] {
            let row = a_tab(session.local.get());
            change(cx, session, Change::New { tab: tab(id), row, to: To::Side(Side::Files), front: Front::Shown, stays: false, preview: id == 6 }).unwrap();
        }
        let files = cx.model.sessions.session(session).unwrap().layout().pane_of(tab(5)).unwrap();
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
        let sessions = &desk.model().sessions;
        assert_eq!(sessions.tabs.iter().map(|(id, _)| id.local.get()).collect::<Vec<_>>(), [1, 2, 3, 4, 5, 6, 7, 8], "{what}");
        let now = store(&desk);
        match sessions.session(session) {
            Err(_) => {
                unread += 1;
                assert_eq!(row(&desk, "sessions", &key), wrong, "{what}: a row that can't be read is left as it is");
            }
            Ok(session) => {
                let strips: BTreeSet<_> = session.layout().panes().flat_map(|leaf| session.layout().strip(leaf.id)).map(|tab| tab.local.get()).collect();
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
    let files = " / across(500 [6*] @[5*])";
    let main = |text: &str| format!("{text}{files}");
    let cases = [
        // A tab whose pane isn't there goes where the keyboard was, and so does one that nobody has written down.
        ("no such pane", tabs(&[(2, "pane", json!("pane_99"))]), main("down(500 [1 2*] @[3 4*])")),
        ("not written down", with("/layout/tabs", json!([base["layout"]["tabs"][0], base["layout"]["tabs"][3]])), "down(500 [1*] @[4* 2 3 5 6])".into()),
        ("nothing written down", with("/layout/tabs", json!([])), "@[1 2 3 4* 5 6]".into()),
        // Where the keyboard was is settled before a pane without tabs goes: here that one has it, and gets the tab.
        ("the keyboard's pane is empty", tabs(&[(3, "pane", json!("pane_99"))]), main("across(500 down(500 [1 2*] @[4*]) [3*])")),
        ("a pane without tabs", tabs(&[(3, "pane", json!(one))]), main("across(500 [1 2* 4] @[3*])")),
        // What isn't a tree becomes one pane with all of its tabs, and it shows what the user had in front.
        ("a split lacks its second", with("/layout/main", json!([{"split": {"id": "split_1", "side_by_side": true, "per_mille": 500}}, {"pane": {"id": one, "shows": "tab_1"}}])), main("@[1* 2 3 4]")),
        ("one pane twice", with("/layout/main/4", base["layout"]["main"][2].clone()), main("@[1 2 3 4*]")),
        ("no panes", with("/layout/main", json!([])), main("@[1* 2 3 4]")),
        ("one that is a file's, too", with("/layout/files/1/pane/id", json!(four)), "across(500 down(500 [1 2*] @[4* 6]) [3*]) / @[5*]".into()),
        // A share is one that can be.
        ("too much", with("/layout/main/0/split/per_mille", json!(1700)), main("across(950 down(500 [1 2*] @[4*]) [3*])")),
        ("nothing", with("/layout/main/0/split/per_mille", json!(0)), main("across(50 down(500 [1 2*] @[4*]) [3*])")),
        // A pane that shows what it hasn't got shows its first.
        ("another pane's tab", with("/layout/main/2/pane/shows", json!("tab_3")), main("across(500 down(500 [1* 2] @[4*]) [3*])")),
        ("no tab", with("/layout/main/2/pane/shows", json!(null)), main("across(500 down(500 [1* 2] @[4*]) [3*])")),
        // Whoever had the keyboard isn't there: the one that had it before, or the first.
        ("nobody had it", with("/layout/used", json!([])), "across(500 down(500 @[1 2*] [4*]) [3*]) / across(500 @[6*] [5*])".into()),
        ("no such pane had it", with("/layout/used", json!([five, six, one, three, "pane_99"])), "across(500 down(500 [1 2*] [4*]) @[3*]) / across(500 @[6*] [5*])".into()),
        // Atlas has no side for files.
        ("it is Atlas's", with("/atlas", json!(true)), "across(500 down(500 [1 2*] @[4* 5 6]) [3*])".into()),
        // What stays comes first.
        ("one that goes is before one that stays", tabs(&[(0, "stays", json!(false)), (1, "stays", json!(true))]), main("across(500 down(500 [2* 1] @[4*]) [3*])")),
    ];
    for (what, wrong, should) in cases {
        puts(&desk, "sessions", &key, &wrong);
        desk.restart(Ends::Killed);
        let mut window = looks(&mut desk);
        assert_eq!(drawn(&mut desk, &mut window, session), should, "{what}");
        puts_back(&desk, &right);
    }

    // Without its session a tab gets one, and what is right of another session stays.
    desk.there.0.borrow_mut().store.remove(&("sessions".into(), format!("\"{key}\"")));
    desk.restart(Ends::Killed);
    let mut window = looks(&mut desk);
    assert_eq!(drawn(&mut desk, &mut window, session), "@[1* 2 3 4 5 6]");
}
