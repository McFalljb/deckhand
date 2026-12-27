//! Nothing that v1 gave an agent to call is lost without somebody having decided it: not a command of its CLI, not an
//! MCP tool, not a tool in Pi, and no argument of one. `v1/tools.txt` has them all, made from v1's source, and
//! `v1/tools.toml` says what became of each.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

use deckhand_protocol::{
    catalogue::{
        Offer,
        given::Named,
        offer,
        tools::{Profile, Tool},
    },
    command::CommandName,
};
use serde_json::Value;

use crate::toml;

fn file(name: &str) -> String {
    fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/v1").join(name)).unwrap()
}
fn texts(value: &Value) -> Vec<&str> {
    value.as_str().map_or_else(|| value.as_array().into_iter().flatten().filter_map(Value::as_str).collect(), |one| vec![one])
}

/// The arguments of a command that agents get, of what the CLI does by itself, or of a harness's own tool.
fn args_of(name: &str) -> Option<BTreeSet<&'static str>> {
    let command = CommandName::from_name(name).map(Named::Command);
    let named = command.or_else(|| Named::all().find(|named| matches!(named, Named::Own(_)) && named.words() == name));
    let args = match named {
        Some(Named::Command(command)) => command.entry()?.args,
        Some(named) => named.args(),
        None => Profile::all().flat_map(Profile::tools).find(|tool| matches!(tool, Tool::Local(_)) && tool.name() == name)?.args(),
    };
    Some(args.iter().map(|arg| arg.name).collect())
}
fn is_the_users(name: &str) -> bool {
    CommandName::from_name(name).is_some_and(|command| offer(command) == Offer::Never)
}

/// What is wrong with the map, and which questions it leaves open.
fn compare(list: &str, map: &Value) -> (Vec<String>, Vec<String>) {
    let (mut wrong, mut open) = (vec![], vec![]);
    let mut v1: BTreeMap<String, BTreeSet<&str>> = BTreeMap::new();
    for line in list.lines().filter(|line| !line.starts_with('#')) {
        let words: Vec<_> = line.split(' ').collect();
        v1.entry(format!("{} {}", words[0], words[1])).or_default().extend(words.get(2));
    }
    let reason = |reason: &str, at: &str, wrong: &mut Vec<String>| {
        let why = map["why"][reason].as_str().unwrap_or(reason);
        if why.len() < 20 {
            wrong.push(format!("{at}: “{why}” is no reason"));
        }
    };
    for entry in map["v1"].as_array().unwrap() {
        let into = texts(&entry["into"]);
        let there: BTreeSet<_> = into.iter().filter_map(|name| args_of(name)).flatten().collect();
        wrong.extend(into.iter().filter(|name| args_of(name).is_none()).map(|name| format!("{name}: agents get no such thing")));
        wrong.extend(texts(&entry["user"]).iter().filter(|name| !is_the_users(name)).map(|name| format!("{name} isn't the user's alone")));
        let mut said: BTreeSet<_> = entry["args"].as_object().into_iter().flatten().map(|(name, _)| name.as_str()).collect();
        for what in texts(&entry["what"]) {
            let Some(args) = v1.remove(what) else {
                wrong.push(format!("{what}: v1 has no such thing, or it is there twice"));
                continue;
            };
            if let Some(gone) = entry["gone"].as_str() {
                reason(gone, what, &mut wrong);
            }
            if into.is_empty() {
                if entry["gone"].is_null() == texts(&entry["user"]).is_empty() {
                    wrong.push(format!("{what}: say one of `into`, `user` and `gone`"));
                }
                continue;
            }
            for arg in args {
                said.remove(arg);
                let now = &entry["args"][arg];
                let at = format!("{what} {arg}");
                let now = if now.is_null() { if there.contains(arg) { vec![arg] } else { texts(&map["names"][arg]) } } else { texts(now) };
                if now.is_empty() {
                    wrong.push(format!("{at}: lost"));
                }
                for now in now {
                    match now.split_once(": ") {
                        Some(("gone", why)) => reason(why, &at, &mut wrong),
                        Some(("open", question)) => open.push(format!("{at}: {question}")),
                        Some(("user", command)) if is_the_users(command) => {}
                        None if there.contains(now) => {}
                        _ => wrong.push(format!("{at}: `{now}` isn't there")),
                    }
                }
            }
        }
        wrong.extend(said.iter().map(|arg| format!("{}: v1 has no argument `{arg}`", entry["what"])));
    }
    wrong.extend(v1.keys().map(|name| format!("{name}: lost")));
    (wrong, open)
}

#[test]
fn nothing_an_agent_had_is_lost_unnoticed() {
    let (wrong, open) = compare(&file("tools.txt"), &toml::read(&file("tools.toml")).unwrap());
    assert!(wrong.is_empty(), "{} mistakes:\n{}", wrong.len(), wrong.join("\n"));
    println!("open:\n{}", open.join("\n"));
    assert_eq!(open.len(), 0, "a new question, or one that was answered: tell who decides, and count it here\n{}", open.join("\n"));
}

/// Each kind of loss is seen.
#[test]
fn a_loss_is_noticed() {
    let map = toml::read(&file("tools.toml")).unwrap();
    let list = file("tools.txt");
    let wrong = |list: &str, map: &Value| compare(list, map).0.join("\n");
    let of = |what: &str| map["v1"].as_array().unwrap().iter().position(|entry| texts(&entry["what"]).contains(&what)).unwrap();

    assert_eq!(wrong(&format!("{list}cli dance\n"), &map), "cli dance: lost");
    assert_eq!(wrong(&format!("{list}cli click softly\n"), &map), "cli click softly: lost");
    let changed = |change: &dyn Fn(&mut Value)| {
        let mut map = map.clone();
        change(&mut map);
        wrong(&list, &map)
    };
    assert!(changed(&|map| map["v1"][of("cli click")]["into"] = "browser.tap".into()).contains("browser.tap: agents get no such thing"));
    assert!(changed(&|map| map["v1"][of("cli click")]["into"] = "browser.hover".into()).contains("cli click button: lost"));
    assert!(changed(&|map| map["v1"][of("cli mod.approve")]["user"] = "plugin.list".into()).contains("plugin.list isn't the user's alone"));
    assert!(changed(&|map| map["v1"][of("cli skill.recall")]["gone"] = "no".into()).contains("“no” is no reason"));
    assert!(changed(&|map| map["v1"][of("pi shell_list")]["args"] = serde_json::json!({ "id2": "id" })).contains("v1 has no argument `id2`"));
}
