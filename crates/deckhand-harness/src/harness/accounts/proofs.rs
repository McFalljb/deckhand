//! Every small list of Antigravity's accounts, and every change of it: at most one uses the system's keychain, and no change of ours gives
//! that to another one. Those that Deckhand found itself go with their folder, and no others.

use super::*;

const NAMES: [&str; 3] = [DEFAULT, "a", "b"];
fn at(name: &str) -> Place {
    Place::new(&format!("/p/{name}")).unwrap()
}
/// Each list in which none, or one of each kind, stands under each name. With what isn't ours in it.
fn each(mut does: impl FnMut(&Map<String, Value>, &dyn Fn(&str) -> bool)) {
    let kinds = [(GOOGLE, ""), (GOOGLE, "file"), (GOOGLE, "keyring"), ("gemini-api-key", "keyring")];
    let most = kinds.len() + 1;
    for nth in 0..2 * most.pow(3) {
        let is = [nth % most, nth / most % most, nth / most / most % most];
        let source = if nth < most.pow(3) { "added" } else { "found" };
        let list: Vec<_> = NAMES
            .iter()
            .zip(is)
            .filter(|(_, is)| *is > 0)
            .map(|(name, is)| {
                let (method, storage) = kinds[is - 1];
                json!({ "name": name, "method": method, "storage": storage, "dir": String::from(at(name)), "source": source, "theirs": 1 })
            })
            .collect();
        let Value::Object(map) = json!({ "accounts": list, "theirs": { "deep": [1] }, "agyPath": "/bin/agy" }) else { unreachable!() };
        for signed in 0..8 {
            does(&map, &|name| NAMES.iter().position(|it| *it == name).is_some_and(|n| signed >> n & 1 == 1));
        }
    }
}

#[test]
fn at_most_one_google_account_is_in_the_keychain_and_no_change_gives_it_to_another() {
    let entry = |name: &str, storage: &str| Entry { name: name.into(), dir: Some(at(name)), method: GOOGLE.into(), source: "found".into(), storage: storage.into(), ..Entry::default() };
    // (of "b" somebody else's folder is gone, that had its name)
    let gone = [("a", at("a")), ("b", at("another")), (DEFAULT, at(DEFAULT))].map(|(name, at)| (name.to_owned(), at));
    let sync = |storage| Edit::Sync(Sync { adds: vec![(at("new"), entry("new", storage)), (at("b"), entry("b", storage))], drops: gone.clone().into() });
    let adds = |may_hold| Edit::Add { entry: entry("new", ""), at: at("new"), cloud: [None, Some("here".into())], may_hold };
    let name = |name: &str| Edit::Name(name.into(), GOOGLE.into(), a_label("Mine"));
    let mut edits = vec![sync("keyring"), adds(true), adds(false), Edit::Default(None), Edit::Default(Some("a".into())), Edit::Name("a".into(), GOOGLE.into(), None)];
    edits.extend(NAMES.map(name));
    edits.extend(["a", "b"].map(|name| Edit::Remove(name.into(), Some(at(name)))));
    let (mut holds, mut refused, mut taken, mut dropped) = (0, 0, 0, 0);
    each(|map, has| {
        let before = List::of(map);
        let holder = before.holder(has);
        if let Some(name) = holder {
            holds += 1;
            let its = before.entries.iter().find(|it| it.name == name);
            assert!(!has(name) && its.map_or(name == DEFAULT, |it| it.method == GOOGLE && it.storage != "file"), "{name} in {map:?}");
            let is_marked = |it: &Entry| it.method == GOOGLE && it.storage == "keyring";
            assert!(!before.entries.iter().any(is_marked) || its.is_some_and(is_marked), "whoever is marked for it goes before");
        }
        for edit in &edits {
            let mut now = map.clone();
            let came = edit.apply(&mut now, has);
            let after = List::of(&now);
            if came.is_err() {
                refused += 1;
                assert_eq!(&now, map, "{edit:?} was refused, and changed something");
                continue;
            }
            assert_eq!(came.unwrap(), now != *map);
            // It stays whose it is, and whoever is new gets it only if nobody can have it.
            match (holder, after.holder(has)) {
                (Some(it), its) => assert_eq!(its, Some(it), "{edit:?} of {map:?}"),
                (None, Some("new")) => taken += 1,
                // (as without any list: nobody is marked for it any more)
                (None, Some(DEFAULT)) if matches!(edit, Edit::Remove(..)) => {}
                (None, its) => assert_eq!(its, None, "{edit:?} of {map:?}"),
            }
            assert!([&now["theirs"], &now["agyPath"]] == [&map["theirs"], &map["agyPath"]], "what isn't ours stays");
            for it in now[LIST].as_array().unwrap() {
                let was = map[LIST].as_array().unwrap().iter().find(|was| was["name"] == it["name"]);
                assert!(was.is_none_or(|was| ["method", "storage", "dir", "theirs"].iter().all(|key| was[key] == it[key])), "{edit:?} of {map:?}");
            }
            if let Edit::Sync(_) = edit {
                let is_there = |list: &List, name: &str| list.entries.iter().any(|it| it.name == name);
                let goes = |it: &Entry| it.name == "a" && it.source == "found" && !it.is_marked();
                for it in &before.entries {
                    assert_eq!(is_there(&after, &it.name), !goes(it), "{} of {map:?}", it.name);
                    dropped += usize::from(goes(it));
                }
            }
            if let Edit::Remove(name, dir) = edit {
                assert!(!after.entries.iter().any(|it| it.name == *name) && after.removed.contains(dir.as_ref().unwrap()));
                // (whoever looked before that doesn't bring it back)
                let mut again = now.clone();
                let found = Edit::Sync(Sync { adds: vec![(dir.clone().unwrap(), entry(name, "file"))], drops: vec![] });
                assert!(!found.apply(&mut again, has).unwrap() && again == now);
            }
        }
    });
    assert!(holds > 600 && refused > 200 && taken > 200 && dropped > 200, "{holds} {refused} {taken} {dropped}");
}

/// Pi's extension has the same cases.
#[test]
fn the_keychain_is_whose_pi_says_it_is() {
    let all: Value = serde_json::from_str(include_str!("../../../../../tests/agy-keychain/holder.json")).unwrap();
    let all = all["cases"].as_array().unwrap();
    for case in all {
        let signed: Vec<_> = case["signed"].as_array().unwrap().iter().map(|it| it.as_str().unwrap()).collect();
        assert_eq!(List::of(case.as_object().unwrap()).holder(&|name| signed.contains(&name)), case["holder"].as_str(), "{}", case["name"]);
    }
    assert!(all.len() > 5);
}

/// What Deckhand can't read there it leaves alone.
#[test]
fn a_list_that_somebody_else_wrote_keeps_what_nobody_here_knows() {
    let Value::Object(map) = json!({ "accounts": [7, { "name": "NOT OURS" }, { "name": "a" }, { "name": "a", "second": true }], "removedDirs": ["/gone", 3] }) else { unreachable!() };
    let list = List::of(&map);
    assert_eq!((list.entries.len(), &*list.entries[0].method, list.removed.clone()), (1, GOOGLE, vec![Place::new("/gone").unwrap()]));
    let mut now = map.clone();
    assert!(Edit::Name("a".into(), GOOGLE.into(), a_label(" Mine ")).apply(&mut now, &|_| false).unwrap());
    assert_eq!(now["accounts"], json!([7, { "name": "NOT OURS" }, { "name": "a", "label": "Mine" }, { "name": "a", "second": true }]));
    assert_eq!(now["removedDirs"], map["removedDirs"]);
    let Value::Object(mut odd) = json!({ "accounts": { "a": 1 } }) else { unreachable!() };
    let was = odd.clone();
    assert_eq!(Edit::Default(None).apply(&mut odd, &|_| false).unwrap_err().code(), ErrorCode::NotReadable);
    assert_eq!(odd, was);
}

#[test]
fn a_name_that_stays_is_made_from_the_label() {
    let facts = &Facts { home: ".claude", name: "Claude Code", ..*crate::harness::scripted::NAMES.facts() };
    let label = |folder: &str| label_of(facts, &Place::new(folder).unwrap());
    assert_eq!(["/h/.claude", "/h/.claude-work", "/h/.CLAUDE_éa", "/h/other"].map(label), ["Claude Code", "Work", "Éa", "Other"]);
    let taken: BTreeSet<_> = ["work".into(), "work-2".into()].into();
    let name = |label: &str| name_from(label, &taken);
    assert_eq!(["Work", "My  Acme & Co.", "Default", "***", "ÄÖ x"].map(name), ["work-3", "my-acme-co", "default-2", "account", "x"]);
    assert!(is_a_name(&name(&"Long ".repeat(20))) && !["", "-a", "A", "a_b", &"a".repeat(33)].iter().any(|it| is_a_name(it)));
}
