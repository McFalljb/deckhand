//! The user's files, as they are edited.

use std::time::{Duration, Instant};

use deckhand_kit::{KitThemeExt as _, action};

use super::*;

fn text(what: &str) -> String {
    panel("", &format!("text({what:?})"))
}

fn own_panel() -> [(String, String); 2] {
    in_slot("work", "work", &text("shipped"))
}

#[test]
fn a_broken_panel_keeps_the_last_good_one_and_says_why_beside_it() {
    let mut rig = Rig::new(&own_panel(), &[]);
    assert!(rig.tree("work").contains("shipped"));
    for broken in ["export default class {", "import { nothing } from \"deckhand\";", "export default 3;", &text("x").replace("return text", "throw new Error('early'); return text")] {
        // broken from the start: the shipped one stays
        rig.edit(&[("panels/work/main.js", broken)]);
        assert!(rig.tree("work").contains("shipped"), "{broken}: {}", rig.tree("work"));
        assert!(!rig.user_file("panels/work.error").unwrap().is_empty());
    }
    rig.edit(&[("panels/work/main.js", &text("first"))]);
    assert!(rig.tree("work").contains("first"));
    assert_eq!((rig.user_file("panels/work.error"), rig.problems()), (None, json!({})), "cleared by a clean load");

    rig.edit(&[("panels/work/main.js", "export default class {")]);
    assert!(rig.tree("work").contains("first"), "the last good one");
    assert!(rig.user_file("panels/work.error").is_some());
    assert_eq!(rig.problems().as_object().unwrap().keys().collect::<Vec<_>>(), ["panels/work"]);
    assert_eq!(rig.update(|shell, _, _| shell.state())["ui"]["problems"][0]["name"], json!("panels/work"));

    rig.edit(&[("panels/work/main.js", "")]);
    assert!(rig.tree("work").contains("shipped"), "without the user's, the shipped one is back");
    assert_eq!(rig.user_file("panels/work.error"), None);
}

#[test]
fn a_panel_that_breaks_later_says_so_and_keeps_what_it_drew() {
    let main = panel("this.n = watch((s) => s.jobs.unread);", "(() => { if (this.n.value > 1) throw new Error('two is too many'); return text('fine') })()");
    let mut rig = Rig::new(&[], &in_slot("mine", "work", &main));
    rig.full(json!({ "jobs": { "unread": 1 } }));
    assert_eq!(rig.user_file("panels/mine.error"), None);
    rig.delta(2, json!({ "jobs": { "unread": 2 } }));
    let tree = rig.tree("mine");
    assert!(tree.contains("fine") && tree.contains("two is too many"), "{tree}");
    assert!(rig.user_file("panels/mine.error").unwrap().contains("two is too many"));
    rig.edit(&[("panels/mine/main.js", &text("mended"))]);
    assert!(rig.tree("mine").contains("mended"));
    assert_eq!(rig.user_file("panels/mine.error"), None);
}

#[test]
fn a_reloaded_panel_has_the_state_of_the_core_at_its_first_draw() {
    let show = |label: &str| panel("this.n = watch((s) => s.jobs.unread ?? 'none');", &format!("text(`{label} ${{this.n.value}} renders ${{renders}}`)"));
    let mut rig = Rig::new(&[], &[]);
    rig.full(json!({ "jobs": { "unread": 7 } }));
    let files = in_slot("mine", "work", &show("one"));
    rig.edit(&files.iter().map(|(path, source)| (path.as_str(), source.as_str())).collect::<Vec<_>>());
    assert!(rig.tree("mine").contains("one 7 renders 1"), "{}", rig.tree("mine"));
    rig.edit(&[("panels/mine/main.js", &show("two"))]);
    assert!(rig.tree("mine").contains("two 7 renders 1"), "{}", rig.tree("mine"));
}

#[test]
fn modules_are_the_panels_own_and_the_shipped_lib_is_everyones() {
    let main = format!("import {{ word }} from \"./parts/word.js\";\nimport {{ store as same }} from \"../../lib/store.js\";\nimport {{ help }} from \"../../lib/help.js\";\n{}", panel("", "text(`${word} ${help} ${same === store}`)"));
    let files = [in_slot("mine", "work", &main).to_vec(), vec![("panels/mine/parts/word.js".into(), "export const word = 'word';".into()), ("lib/help.js".into(), "export const help = 'help';".into())]].concat();
    let mut rig = Rig::new(&[], &files);
    assert!(rig.tree("mine").contains("word help true"), "{} {}", rig.tree("mine"), rig.problems());
    rig.edit(&[("panels/mine/parts/word.js", "export const word = 'other';")]);
    assert!(rig.tree("mine").contains("other help"));
    rig.edit(&[("lib/help.js", "export const help = 'aid';")]);
    assert!(rig.tree("mine").contains("other aid"));
}

#[test]
fn layout_keys_and_themes_keep_their_last_good_version() {
    let mut rig = Rig::new(&own_panel(), &[]);
    let palette = action("palette").unwrap();
    let keys = |rig: &mut Rig| rig.update(move |shell, _, _| shell.keys().shortcut(palette));
    let layout = |rig: &mut Rig| rig.update(|shell, _, _| shell.state())["layout"].clone();
    rig.edit(&[("keys.json", r#"{"palette": "cmd-y"}"#), ("layouts/main.json", r#"{"name": "mine", "root": {"slot": "work"}}"#)]);
    assert_eq!((keys(&mut rig).as_deref(), layout(&mut rig)), (Some("cmd-y"), json!("mine")));
    assert!(rig.events.borrow().contains(&ShellEvent::KeysChanged));

    rig.edit(&[("keys.json", r#"{"palette": "y"}"#), ("layouts/main.json", r#"{"name": "mine"}"#)]);
    assert_eq!((keys(&mut rig).as_deref(), layout(&mut rig)), (Some("cmd-y"), json!("mine")), "the last good ones");
    assert!(rig.user_file("keys.error").unwrap().contains("is typed") && rig.user_file("layouts/main.error").unwrap().contains("root"));

    rig.update(|shell, _, cx| shell.reset_to_shipped(cx));
    assert_eq!((keys(&mut rig).as_deref(), layout(&mut rig)), (Some("cmd-k"), json!("main")), "the way out");

    rig.edit(&[("keys.json", ""), ("layouts/main.json", "")]);
    assert_eq!((rig.user_file("keys.error"), rig.user_file("layouts/main.error"), rig.problems()), (None, None, json!({})));

    let theme = fs::read_to_string(format!("{DEFAULTS}/themes/warm.json")).unwrap().replacen("\"warm\"", "\"mine\"", 1);
    rig.full(json!({ "settings": { "theme": "mine", "appearance": "light" } }));
    let shown = |rig: &mut Rig| rig.update(|_, _, cx| (cx.kit().theme.name.to_string(), cx.kit().theme.label.to_string()));
    assert_ne!(shown(&mut rig).0, "mine");
    rig.edit(&[("themes/mine.json", &theme)]);
    assert_eq!(shown(&mut rig).0, "mine");
    rig.edit(&[("themes/mine.json", "{")]);
    assert_eq!(shown(&mut rig).0, "mine");
    assert!(rig.user_file("themes/mine.error").is_some());
    rig.edit(&[("themes/mine.json", "")]);
    assert_eq!((rig.user_file("themes/mine.error"), rig.problems()), (None, json!({})));
}

#[test]
fn the_windows_own_files_reload_too_where_they_are_developed() {
    let user = in_slot("mine", "work", &panel("this.n = watch((s) => s.jobs.unread);", "text(`mine ${this.n.value}`)"));
    let mut rig = Rig::watching(&own_panel(), &user, Watch::Everything);
    rig.full(json!({ "jobs": { "unread": 3 } }));
    let edit = |rig: &mut Rig, path: &str, source: &str| {
        write(rig.defaults.path(), &[(path, source)]);
        rig.update(Shell::reload);
    };
    edit(&mut rig, "panels/work/main.js", &text("edited"));
    assert!(rig.tree("work").contains("edited"));
    edit(&mut rig, "panels/work/main.js", "export default class {");
    assert!(rig.tree("work").contains("edited"), "the last good one: {}", rig.tree("work"));
    assert!(rig.problems()["defaults/panels/work/main.js"].is_string());
    edit(&mut rig, "panels/work/main.js", &text("mended"));
    assert_eq!(rig.problems(), json!({}));

    // `lib/` is evaluated once in a context: every panel gets a new one, with the state it had
    let store = fs::read_to_string(format!("{DEFAULTS}/lib/store.js")).unwrap();
    edit(&mut rig, "lib/store.js", "export const broken = ;");
    assert!(rig.tree("work").contains("mended") && rig.problems()["lib"].is_string());
    edit(&mut rig, "lib/store.js", &format!("{store}\n// edited\n"));
    assert_eq!(rig.problems(), json!({}));
    assert!(rig.tree("mine").contains("mine 3"), "{}", rig.tree("mine"));
    rig.delta(2, json!({ "jobs": { "unread": 4 } }));
    assert!(rig.tree("mine").contains("mine 4"), "{}", rig.tree("mine"));
}

#[test]
fn the_watcher_picks_up_an_edit() {
    let mut rig = Rig::watching(&own_panel(), &[], Watch::UserFiles);
    rig.cx.allow_parking();
    write(rig.user.path(), &[("panels/work/main.js", &text("edited"))]);
    let until = Instant::now() + Duration::from_secs(20);
    while !rig.tree("work").contains("edited") {
        assert!(Instant::now() < until, "the edit was never noticed: {}", rig.tree("work"));
        std::thread::sleep(Duration::from_millis(20));
        rig.cx.advance_clock(Duration::from_millis(100));
    }
}

#[test]
fn check_reads_everything_without_a_window() {
    let shipped = Shell::check(Path::new(DEFAULTS), None);
    assert_eq!(shipped.problems, Default::default());
    assert!(["defaults/keys.json", "defaults/layouts/main.json", "defaults/themes/deckhand.json"].iter().all(|name| shipped.good.iter().any(|good| good == name)), "{:?}", shipped.good);

    let user = TempDir::new().unwrap();
    write(
        user.path(),
        &[
            ("keys.json", r#"{"nope": "cmd-y"}"#),
            ("layouts/main.json", r#"{"name": "main", "root": {"slot": "nowhere"}}"#),
            ("themes/mine.json", "{}"),
            ("panels/good/panel.json", r#"{"slot": "work"}"#),
            ("panels/good/main.js", &text("fine")),
            ("panels/lost/main.js", &text("fine")),
            ("panels/broken/panel.json", r#"{"slot": "work"}"#),
            ("panels/broken/main.js", "import { gone } from \"./gone.js\";"),
        ],
    );
    let report = Shell::check(Path::new(DEFAULTS), Some(user.path()));
    assert_eq!(report.problems.keys().collect::<Vec<_>>(), ["ui/keys.json", "ui/layouts/main.json", "ui/panels/broken", "ui/panels/lost", "ui/themes/mine.json"], "{:?}", report.problems);
    assert!(report.good.contains(&"ui/panels/good".to_string()));
    assert!(report.problems["ui/panels/broken"].contains("gone.js"), "{}", report.problems["ui/panels/broken"]);
}

#[test]
fn the_guides_are_the_apps_and_the_rest_the_users() {
    let user = TempDir::new().unwrap();
    let root = user.path().join("ui");
    write(&root, &[("AGENTS.md", "old"), ("keys.json", "{}")]);
    install_guides(Path::new(DEFAULTS), &root).unwrap();
    let read = |name: &str| fs::read_to_string(root.join(name)).unwrap();
    assert_eq!(read("AGENTS.md"), fs::read_to_string(format!("{DEFAULTS}/AGENTS.md")).unwrap());
    assert!(read("deckhand.d.ts").contains("declare module \"deckhand\""));
    assert_eq!(read("keys.json"), "{}");
}

#[test]
fn the_guides_examples_work() {
    let guide = fs::read_to_string(format!("{DEFAULTS}/AGENTS.md")).unwrap();
    let examples = |lang: &str| guide.split(&format!("```{lang}\n")).skip(1).map(|rest| rest.split("\n```").next().unwrap().to_string()).collect::<Vec<_>>();
    let (json, js) = (examples("json"), examples("js"));
    let [keys, layout, manifest] = &json[..] else { panic!("{json:?}") };
    let files = [("keys.json", keys), ("layouts/main.json", layout), ("panels/list/panel.json", manifest), ("panels/list/main.js", &js[0])].map(|(name, text)| (name.to_string(), text.clone()));
    let mut rig = Rig::new(&own_panel(), &files);
    rig.full(json!({ "desk": { "right_open": true }, "sessions": { "current": 1, "open": [] } }));
    assert!(rig.tree("list").contains("EmptyState"), "{}", rig.tree("list"));
    rig.delta(2, json!({ "sessions": { "current": 1, "open": [{ "id": 1, "title": "One", "status": "idle" }] } }));
    assert!(rig.tree("list").contains("StatusPill"), "{}", rig.tree("list"));
    assert_eq!(rig.problems(), json!({}));
}
