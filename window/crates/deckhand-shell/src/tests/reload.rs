//! The user's files, as they are edited.

use std::time::{Duration, Instant};

use deckhand_kit::{KitThemeExt as _, action};

use super::*;
use crate::provider::PANELS_LOOP;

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
    let main = panel("this.n = watch((s) => s.views.jobs?.unread);", "(() => { if (this.n.value > 1) throw new Error('two is too many'); return text('fine') })()");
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

// Else the window asks about a draft that is gone, and the core waits for a dialog that is.
#[test]
fn what_the_jobs_panel_said_of_its_form_goes_with_it() {
    let mut rig = Rig::new(&in_slot("jobs", "work", &text("shipped")), &[]);
    let said = |rig: &mut Rig| rig.update(|shell, _, _| shell.ui("job_form"));
    for (source, stays) in [(text("mine"), false), ("export default class {".into(), true), (String::new(), false)] {
        rig.update(|shell, _, cx| shell.set_ui(Map::from_iter([("job_form".into(), "new unsaved".into())]), cx));
        rig.edit(&[("panels/jobs/main.js", &source), ("panels/jobs/panel.json", r#"{"slot": "work"}"#)]);
        assert_eq!(said(&mut rig).is_some(), stays, "{source}");
    }
}

#[test]
fn a_reloaded_panel_has_the_state_of_the_core_at_its_first_draw() {
    let show = |label: &str| panel("this.n = watch((s) => s.views.jobs?.unread ?? 'none');", &format!("text(`{label} ${{this.n.value}} renders ${{renders}}`)"));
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
    let main = format!(
        "import {{ word }} from \"./parts/word.js\";\nimport {{ store as same }} from \"../../lib/store.js\";\nimport {{ help }} from \"../../lib/help.js\";\n{}",
        panel("", "text(`${word} ${help} ${same === store}`)")
    );
    let files =
        [in_slot("mine", "work", &main).to_vec(), vec![("panels/mine/parts/word.js".into(), "export const word = 'word';".into()), ("lib/help.js".into(), "export const help = 'help';".into())]]
            .concat();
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

    rig.edit(&[("keys.json", ""), ("layouts/main.json", "")]);
    assert_eq!((rig.user_file("keys.error"), rig.user_file("layouts/main.error"), rig.problems()), (None, None, json!({})));

    let theme = fs::read_to_string(format!("{DEFAULTS}/themes/warm.json")).unwrap().replacen("\"warm\"", "\"mine\"", 1);
    rig.full(json!({ "settings": look("mine", "light") }));
    let shown = |rig: &mut Rig| rig.update(|_, _, cx| (cx.kit().theme.name.to_string(), cx.kit().theme.label.to_string()));
    assert_ne!(shown(&mut rig).0, "mine");
    rig.edit(&[("themes/mine.json", &theme)]);
    assert_eq!(shown(&mut rig).0, "mine");
    rig.edit(&[("themes/mine.json", "{")]);
    assert_eq!(shown(&mut rig).0, "mine");
    assert!(rig.user_file("themes/mine.error").is_some());
    rig.edit(&[("themes/mine.json", "")]);
    assert_eq!(shown(&mut rig).0, deckhand_kit::DEFAULT_THEME, "same appearance, no stale theme");
    assert_eq!((rig.user_file("themes/mine.error"), rig.problems()), (None, json!({})));
    rig.edit(&[("layouts/main.json", r#"{"name":"mine","root":{"slot":"work"}}"#), ("keys.json", r#"{"palette":"cmd-y"}"#)]);
    rig.update(Shell::reset_to_shipped);
    assert_eq!((keys(&mut rig).as_deref(), layout(&mut rig)), (Some("cmd-k"), json!("main")), "the way out");
}

#[test]
fn the_windows_own_files_reload_too_where_they_are_developed() {
    let user = in_slot("mine", "work", &panel("this.n = watch((s) => s.views.jobs?.unread);", "text(`mine ${this.n.value}`)"));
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
    expect_watched_edit(&mut rig, "edited");
    // Replacing the UI directory can strand a native watch on the old directory.
    let old = TempDir::new().unwrap();
    fs::rename(rig.user.path(), old.path().join("moved")).unwrap();
    rig.update(Shell::reload);
    assert!(rig.user.path().is_dir(), "manual reload restores the watched directory");
    rig.cx.advance_clock(Duration::from_millis(100)); // drain any pending event from the old watch
    expect_watched_edit(&mut rig, "after-recovery");
}

fn expect_watched_edit(rig: &mut Rig, value: &str) {
    write(rig.user.path(), &[("panels/work/main.js", &text(value))]);
    let until = Instant::now() + Duration::from_secs(60);
    while !rig.tree("work").contains(value) {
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
    assert_eq!(read("lib/store.d.ts"), fs::read_to_string(format!("{DEFAULTS}/lib/store.d.ts")).unwrap());
    assert!(read("lib/protocol.gen.ts").contains("export type Views = {"), "all of the protocol's types");
    // the user's own settings of `tsc` stay
    write(&root, &[("tsconfig.json", "{ \"mine\": 1 }"), ("lib/store.d.ts", "old")]);
    install_guides(Path::new(DEFAULTS), &root).unwrap();
    assert_eq!((read("tsconfig.json").as_str(), read("lib/store.d.ts") == "old"), ("{ \"mine\": 1 }", false));
}

/// What a declaration file imports: `from "x"` and `import("x")`.
fn imports(source: &str) -> Vec<&str> {
    let code = source.lines().filter(|line| !matches!(line.trim_start().chars().next(), Some('*' | '/')));
    code.flat_map(|line| ["from \"", "import(\""].into_iter().flat_map(move |before| line.split(before).skip(1).filter_map(|rest| rest.split('"').next()))).collect()
}

#[test]
fn the_installed_types_import_nothing_that_is_not_there() {
    let user = TempDir::new().unwrap();
    install_guides(Path::new(DEFAULTS), user.path()).unwrap();
    for (root, types) in [(Path::new(DEFAULTS), "types"), (user.path(), ".")] {
        let config: Value = serde_json::from_str(&fs::read_to_string(root.join("tsconfig.json")).unwrap()).unwrap();
        let included: Vec<&str> = config["include"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
        let own = if types == "." { "*.d.ts".to_string() } else { format!("{types}/*.d.ts") };
        assert!(included.contains(&own.as_str()) && included.contains(&"lib/*.d.ts") && included.contains(&"panels/**/*.js"), "{included:?}");
        let files: Vec<_> = codegen::FILES.iter().map(|name| root.join(types).join(name)).chain([root.join("lib/store.d.ts")]).collect();
        let sources: Vec<String> = files.iter().map(|file| fs::read_to_string(file).unwrap()).collect();
        let mut seen = 0;
        for (file, source) in files.iter().zip(&sources) {
            for name in imports(source) {
                seen += 1;
                let declared = sources.iter().any(|source| source.contains(&format!("declare module \"{name}\"")));
                let paths = config["compilerOptions"]["paths"].as_object().unwrap().iter();
                let mapped = paths.filter_map(|(from, to)| Some(root.join(to[0].as_str()?.replace('*', name.strip_prefix(from.strip_suffix('*')?)?))));
                let relative = name.starts_with('.').then(|| file.with_file_name(name));
                let there = mapped.chain(relative).any(|path| path.with_extension("d.ts").is_file() || path.with_extension("ts").is_file());
                assert!(declared || there, "{}: {name}", file.display());
            }
        }
        assert!(seen > 3, "{seen}");
    }
}

#[cfg(unix)]
#[test]
fn nothing_is_written_or_removed_through_a_link() {
    use std::os::unix::fs::symlink;
    let outside = TempDir::new().unwrap();
    write(outside.path(), &[("notes", "mine"), ("work.error", "mine"), ("panels/work/main.js", "export default class {")]);
    let mine = |name: &str| fs::read_to_string(outside.path().join(name)).unwrap();

    // the file itself: neither written nor, when all is well again, emptied or removed
    let mut rig = Rig::new(&own_panel(), &[]);
    symlink(outside.path().join("notes"), rig.user.path().join("keys.error")).unwrap();
    rig.edit(&[("keys.json", r#"{"palette": "y"}"#)]);
    assert!(rig.problems()["keys"].is_string());
    rig.edit(&[("keys.json", "{}")]);
    assert_eq!((rig.problems(), mine("notes").as_str()), (json!({}), "mine"));
    // a link to nothing makes no file where it points
    fs::remove_file(rig.user.path().join("keys.error")).unwrap();
    symlink(outside.path().join("new"), rig.user.path().join("keys.error")).unwrap();
    rig.edit(&[("keys.json", r#"{"palette": "y"}"#)]);
    assert!(!outside.path().join("new").exists());

    // a folder on the way
    symlink(outside.path().join("panels"), rig.user.path().join("panels")).unwrap();
    write(outside.path(), &[("panels/work.error", "mine")]);
    rig.update(Shell::reload);
    assert!(rig.problems()["panels/work"].is_string(), "it is read, and wrong: {}", rig.problems());
    assert_eq!(mine("panels/work.error"), "mine");
    write(outside.path(), &[("panels/work/main.js", &text("mended"))]);
    rig.update(Shell::reload);
    assert_eq!(mine("panels/work.error"), "mine", "nor removed");

    // the guides
    for name in ["AGENTS.md", "deckhand.d.ts", "lib/store.d.ts", "lib/protocol.gen.ts"] {
        let user = TempDir::new().unwrap();
        fs::create_dir(user.path().join("lib")).unwrap();
        symlink(outside.path().join("notes"), user.path().join(name)).unwrap();
        assert!(install_guides(Path::new(DEFAULTS), user.path()).is_err(), "{name}");
        assert_eq!(mine("notes"), "mine", "{name}");
    }
    let user = TempDir::new().unwrap();
    symlink(outside.path(), user.path().join("lib")).unwrap();
    assert!(install_guides(Path::new(DEFAULTS), user.path()).is_err());
    assert!(!outside.path().join("store.d.ts").exists());
}

#[cfg(unix)]
#[test]
fn a_folder_that_is_a_link_itself_is_no_place_to_write() {
    use std::os::unix::fs::symlink;
    let (home, outside) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let kept = [("AGENTS.md", "mine"), ("keys.error", "mine"), ("panels/work.error", "mine")];
    write(outside.path(), &kept);
    let link = home.path().join("ui");
    symlink(outside.path(), &link).unwrap();
    // a slash at the end would have the system follow it
    for root in [link.clone(), home.path().join("ui/"), home.path().join("ui/.")] {
        let error = install_guides(Path::new(DEFAULTS), &root).unwrap_err();
        assert!(error.to_string().contains("not a folder of its own"), "{error}");
        for name in ["keys", "panels/work", "themes"] {
            crate::files::report(&root, name, Some("wrong"));
            crate::files::report(&root, name, None);
        }
        for (name, text) in kept {
            assert_eq!(fs::read_to_string(outside.path().join(name)).unwrap(), text, "{name}");
        }
        assert_eq!(fs::read_dir(outside.path()).unwrap().count(), 3);
    }
    // nor is the folder made where a link to nothing points
    let gone = home.path().join("gone");
    symlink(outside.path().join("new"), &gone).unwrap();
    assert!(install_guides(Path::new(DEFAULTS), &gone).is_err());
    assert!(!outside.path().join("new").exists());
    // what the folder is in is not ours to judge
    symlink(home.path(), outside.path().join("home")).unwrap();
    install_guides(Path::new(DEFAULTS), &outside.path().join("home/own/ui")).unwrap();
    assert!(home.path().join("own/ui/lib/store.d.ts").is_file());
}

#[test]
fn nothing_beside_a_written_file_is_touched() {
    let mut rig = Rig::new(&own_panel(), &[]);
    let root = rig.user.path().to_path_buf();
    let names = [".AGENTS.md.tmp", ".keys.error.tmp", ".deckhand.d.ts.tmp", "lib/.store.d.ts.tmp"];
    write(&root, &names.map(|name| (name, "mine")));
    install_guides(Path::new(DEFAULTS), &root).unwrap();
    rig.edit(&[("keys.json", r#"{"palette": "y"}"#)]);
    assert!(rig.user_file("keys.error").unwrap().contains("is typed") && rig.user_file("AGENTS.md").is_some());
    rig.edit(&[("keys.json", "{}")]);
    assert_eq!(rig.user_file("keys.error"), None);
    for name in names {
        assert_eq!(rig.user_file(name).as_deref(), Some("mine"), "{name}");
    }
    // and nothing of ours is left there
    let left = |dir: &str| fs::read_dir(root.join(dir)).unwrap().filter(|entry| entry.as_ref().unwrap().file_name().to_string_lossy().ends_with(".tmp")).count();
    assert_eq!((left(""), left("lib")), (3, 1));
}

#[test]
fn the_way_out_does_not_need_the_files_that_are_being_edited() {
    let mut rig = Rig::watching(&own_panel(), &[], Watch::Everything);
    let palette = action("palette").unwrap();
    let shown = |rig: &mut Rig| rig.update(|shell, _, _| (shell.state()["layout"].clone(), shell.keys().shortcut(palette)));
    let shipped = shown(&mut rig);
    rig.edit(&[("layouts/main.json", r#"{"name": "mine", "root": {"slot": "work"}}"#), ("keys.json", r#"{"palette": "cmd-y"}"#)]);
    let own = rig.defaults.path().to_path_buf();
    for broken in [Some("{"), Some(r#"{"name": "main", "root": {"slot": "nowhere"}}"#), None] {
        for name in ["layouts/main.json", "keys.json"] {
            if let Some(source) = broken { write(&own, &[(name, source)]) } else { fs::remove_file(own.join(name)).unwrap() }
        }
        rig.update(Shell::reload);
        rig.update(Shell::reset_to_shipped);
        assert_eq!(shown(&mut rig), shipped, "{broken:?}");
    }
    // what is valid is taken over
    write(&own, &[("layouts/main.json", r#"{"name": "newer", "root": {"slot": "work"}}"#)]);
    rig.update(Shell::reload);
    rig.update(Shell::reset_to_shipped);
    assert_eq!(shown(&mut rig).0, json!("newer"));
}

#[test]
fn a_shipped_panels_store_is_the_windows() {
    let main = format!(
        "import {{ store as same }} from \"../../lib/store.js\";\n{}",
        panel("same.subscribe(() => cx.notify); this.n = watch((s) => s.views.jobs?.unread);", "text(`${same === deckhand.store} ${same.getState().views.jobs?.unread} ${this.n.value}`)")
    );
    let mut rig = Rig::new(&in_slot("own", "work", &main), &[]);
    rig.full(json!({ "jobs": { "unread": 3 } }));
    assert!(rig.tree("own").contains("true 3 3"), "{} {}", rig.tree("own"), rig.problems());
    rig.delta(2, json!({ "jobs": { "unread": 4 } }));
    assert!(rig.tree("own").contains("true 4 4"), "{}", rig.tree("own"));
}

#[test]
fn one_batch_changes_lib_and_takes_a_panel_away() {
    let mine = format!("import {{ help }} from \"../../lib/help.js\";\n{}", panel("", "text(help)"));
    let user = [in_slot("work", "work", &text("override")).to_vec(), in_slot("mine", "work", &mine).to_vec(), vec![("lib/help.js".into(), "export const help = 'help';".into())]].concat();
    let mut rig = Rig::new(&own_panel(), &user);
    assert!(rig.tree("work").contains("override") && rig.tree("mine").contains("help"));
    let added = in_slot("added", "work", &text("added"));
    rig.edit(&[("lib/help.js", "export const help = 'aid';"), ("panels/work/main.js", ""), (&added[0].0, &added[0].1), (&added[1].0, &added[1].1)]);
    assert!(rig.tree("work").contains("shipped"), "{}", rig.tree("work"));
    assert!(rig.tree("mine").contains("aid") && rig.tree("added").contains("added"));
    rig.edit(&[("lib/help.js", "export const help = 'more';"), ("panels/added/main.js", "")]);
    assert_eq!(rig.tree("added"), "failed: no such panel");

    // the same of the window's own files
    let mut rig = Rig::watching(&[own_panel(), in_slot("old", "work", &text("old"))].concat(), &[], Watch::Everything);
    let own = rig.defaults.path().to_path_buf();
    let store = fs::read_to_string(own.join("lib/store.js")).unwrap();
    write(&own, &[("lib/store.js", &format!("{store}\n// edited\n")), ("layouts/main.json", r#"{"name": "newer", "root": {"slot": "work"}}"#)]);
    fs::remove_dir_all(own.join("panels/old")).unwrap();
    rig.update(Shell::reload);
    assert_eq!((rig.tree("old").as_str(), rig.update(|shell, _, _| shell.state())["layout"].clone()), ("failed: no such panel", json!("newer")));
}

#[test]
fn a_replaced_panel_hears_of_nothing() {
    let throws = "this.n = watch((s) => { if (s.views.jobs?.unread > 1) throw new Error('the old one'); return s.views.jobs?.unread; });";
    let main = in_slot("mine", "work", &panel(throws, "text(`one ${this.n.value}`)"));
    let failures = |rig: &Rig| rig.events.borrow().iter().filter(|event| matches!(event, ShellEvent::ScriptFailed(_))).count();
    for (what, next, gone) in [("replaced", panel("this.n = watch((s) => s.views.jobs?.unread);", "text(`two ${this.n.value}`)"), "two 5"), ("taken away", String::new(), "failed: no such panel")] {
        let mut rig = Rig::new(&[], &main);
        rig.full(json!({ "jobs": { "unread": 1 } }));
        rig.edit(&[("panels/mine/main.js", &next)]);
        rig.delta(2, json!({ "jobs": { "unread": 5 } }));
        assert!(rig.tree("mine").contains(gone), "{what}: {}", rig.tree("mine"));
        assert_eq!((failures(&rig), rig.problems(), rig.user_file("panels/mine.error")), (0, json!({}), None), "{what}");

        // and in the same turn, when the window still holds what it drew of it
        let mut rig = Rig::new(&[], &main);
        rig.full(json!({ "jobs": { "unread": 1 } }));
        let path = rig.user.path().join("panels/mine/main.js");
        if next.is_empty() {
            fs::remove_file(path).unwrap()
        } else {
            fs::write(path, &next).unwrap()
        }
        rig.update(|shell, window, cx| {
            let old = shell.panel_view("mine").unwrap();
            shell.reload(window, cx);
            shows(shell, json!({ "jobs": { "unread": 5 } }), cx);
            shell.flush(window, cx);
            drop(old);
        });
        assert!(rig.tree("mine").contains(gone), "{what}: {}", rig.tree("mine"));
        assert_eq!(failures(&rig), 0, "{what}");
    }

    // nor does one that never came to be shown, whether it fails in `init` or as it is drawn
    for (init, body) in [(format!("{throws} throw new Error('early');"), "text('x')"), (throws.to_string(), "(() => { throw new Error('early'); })()")] {
        let mut rig = Rig::new(&own_panel(), &[]);
        rig.full(json!({ "jobs": { "unread": 1 } }));
        let bad = panel(&init, body);
        // in one turn, so that nothing but the shell itself has let go of it
        write(rig.user.path(), &[("panels/work/main.js", &bad)]);
        rig.update(|shell, window, cx| {
            shell.reload(window, cx);
            shows(shell, json!({ "jobs": { "unread": 5 } }), cx);
            shell.flush(window, cx);
        });
        assert!(rig.user_file("panels/work.error").unwrap().contains("early"));
        let later = rig.events.borrow().iter().filter(|event| matches!(event, ShellEvent::ScriptFailed(failure) if failure.message.contains("the old one"))).count();
        assert_eq!(later, 0, "{init}");
    }
}

#[test]
fn a_selector_that_fails_is_its_own_panels_problem() {
    PANELS_LOOP.set(true);
    for (fails, why) in [("throw new Error('on purpose')", "on purpose"), ("while (true) {}", "was stopped"), ("throw { toString() { throw 1; } }", "cannot be shown")] {
        for user in [true, false] {
            let bad = panel(
                &format!("this.n = watch((s) => {{ if (s.views.jobs?.unread === 2) {{ {fails}; }} return s.views.jobs?.unread; }}); this.m = watch((s) => (s.views.jobs?.unread ?? 0) * 1);"),
                "text(`bad ${this.n.value} ${this.m.value}`)",
            );
            let good = panel("this.n = watch((s) => s.views.jobs?.unread);", "text(`good ${this.n.value}`)");
            // one before it and one after it
            let files = [in_slot("a", "work", &good), in_slot("b", "work", &bad), in_slot("c", "work", &good)].concat();
            let mut rig = if user { Rig::new(&[], &files) } else { Rig::new(&files, &[]) };
            rig.full(json!({ "jobs": { "unread": 1 } }));
            rig.delta(2, json!({ "jobs": { "unread": 2 } }));
            for name in ["a", "c"] {
                assert!(rig.tree(name).contains("good 2"), "{fails}: {name}: {}", rig.tree(name));
            }
            assert!(rig.tree("b").contains("bad 1 2"), "its others go on: {}", rig.tree("b"));
            let failures: Vec<_> = rig.events.borrow().iter().filter_map(|event| if let ShellEvent::ScriptFailed(failure) = event { Some(failure.clone()) } else { None }).collect();
            let [failure] = &failures[..] else { panic!("{fails} {user}: {failures:?} {}", rig.problems()) };
            assert_eq!((failure.name.as_deref(), &failure.origin), (Some("b"), if user { &Origin::UserOverride } else { &Origin::Bundled }), "{fails}: {failure:?}");
            assert!(failure.message.contains(why), "{failure:?}");
            if user {
                assert!(rig.user_file("panels/b.error").unwrap().contains(why));
            }
            rig.delta(3, json!({ "jobs": { "unread": 3 } }));
            assert!(rig.tree("a").contains("good 3") && rig.tree("c").contains("good 3") && rig.tree("b").contains("bad 1 3"), "{}", rig.tree("b"));
        }
    }
    PANELS_LOOP.set(false); // (with one test thread the next test has this one)
}

#[test]
fn a_view_in_a_panel_fails_as_the_panel() {
    PANELS_LOOP.set(true);
    let throws = "if (s.views.jobs?.unread === 2) { throw new Error('on purpose'); }";
    let loops = "if (s.views.jobs?.unread === 2) { while (true) {} }";
    for (what, selector, render, why) in [
        ("its selector throws", throws, "", "on purpose"),
        ("its selector is stopped", loops, "", "was stopped"),
        ("it throws as it is drawn", "", "if (this.n.value === 2) throw new Error('on purpose');", "on purpose"),
    ] {
        let kid = format!(
            "class Kid extends View {{ init() {{ this.n = watch((s) => {{ {selector} return s.views.jobs?.unread; }}); }} render() {{ {render} return div().child(`kid ${{this.n.value}}`); }} }}"
        );
        // the view that fails is in one that is in the panel
        let nest = "class Nest extends View { init(_, cx) { this.kid = cx.new(Kid); } render() { return div().child(this.kid); } }";
        let mine = format!("{}\n{kid}\n{nest}", panel("this.nest = cx.new(Nest);", "div().child(this.nest)"));
        let good = panel("this.n = watch((s) => s.views.jobs?.unread);", "text(`good ${this.n.value}`)");
        let names = |rig: &Rig| {
            let events = rig.events.borrow();
            let failures = events.iter().filter_map(|event| if let ShellEvent::ScriptFailed(failure) = event { Some(failure) } else { None });
            failures.map(|failure| (failure.origin.clone(), failure.name.clone(), failure.message.contains(why))).collect::<Vec<_>>()
        };
        let mut rig = Rig::new(&in_slot("own", "work", &mine), &[in_slot("mine", "work", &mine), in_slot("other", "work", &good)].concat());
        rig.full(json!({ "jobs": { "unread": 1 } }));
        rig.mods(vec![a_mod("tidy", "h", &[("main.js", &mine.replace("s.views.jobs?.unread", "s.views.plugins?.tidy?.data.tick"))])]);
        assert_eq!(rig.problems(), json!({}), "{what}");
        rig.tick(2);
        // a pane is drawn only where a panel shows it
        let Some(Pane::View(pane)) = rig.update(|shell, _, _| shell.pane("tidy", "main")) else { panic!("{what}") };
        rig.cx.update_window(rig.window, |_, window, cx| gpui_shell::ShellRuntime::trial_render(&pane, window, cx).ok()).unwrap();
        let failed = names(&rig);
        for (origin, name) in [(Origin::Bundled, "own"), (Origin::UserOverride, "mine")] {
            assert_eq!(failed.iter().filter(|(own, ..)| *own == origin).collect::<Vec<_>>(), [&(origin.clone(), Some(name.to_string()), true)], "{what}: {failed:?}");
        }
        assert!(failed.iter().filter(|(own, ..)| *own == Origin::Mod("tidy".into())).all(|(_, name, _)| name.as_deref() == Some("main")), "{what}: {failed:?}");
        assert_eq!(failed.iter().any(|(own, ..)| *own == Origin::Mod("tidy".into())), !selector.is_empty(), "{what}: {failed:?}");
        assert!(rig.user_file("panels/mine.error").unwrap().contains(why), "{what}");
        assert_eq!(rig.user_file("panels/other.error"), None);
        assert!(rig.problems()["defaults/panels/own/main.js"].as_str().unwrap().contains(why), "{what}: {}", rig.problems());
        assert!(rig.tree("other").contains("good 2"), "{what}: {}", rig.tree("other"));
        // it is over with the panel
        rig.edit(&[("panels/mine/main.js", &text("mended"))]);
        assert_eq!(rig.user_file("panels/mine.error"), None, "{what}");
    }
    PANELS_LOOP.set(false); // (with one test thread the next test has this one)
}

#[test]
fn what_a_selector_throws_is_said_short() {
    for throws in
        ["throw 'long '.repeat(9 << 18)", "throw new Error('long '.repeat(9 << 18))", "throw 'long ' + '\\u{1f600}'.repeat(4000)", "throw 'long \\ud83d'", "throw { toString() { while (true) {} } }"]
    {
        let bad = panel(&format!("this.n = watch((s) => {{ if (s.views.jobs?.unread === 2) {{ {throws}; }} return s.views.jobs?.unread; }});"), "text(`bad ${this.n.value}`)");
        let good = panel("this.n = watch((s) => s.views.jobs?.unread);", "text(`good ${this.n.value}`)");
        let mut rig = Rig::new(&[], &[in_slot("a", "work", &good), in_slot("b", "work", &bad), in_slot("c", "work", &good)].concat());
        rig.full(json!({ "jobs": { "unread": 1 } }));
        for unread in [2, 3] {
            rig.delta(unread, json!({ "jobs": { "unread": unread } }));
            for name in ["a", "c"] {
                assert!(rig.tree(name).contains(&format!("good {unread}")), "{throws}: {name}: {}", rig.tree(name));
            }
            assert!(rig.tree("b").contains("bad 1"), "{throws}: {}", rig.tree("b"));
        }
        let failures: Vec<_> = rig.events.borrow().iter().filter_map(|event| if let ShellEvent::ScriptFailed(failure) = event { Some(failure.clone()) } else { None }).collect();
        let [failure] = &failures[..] else { panic!("{throws}: {}", failures.len()) };
        assert_eq!(failure.name.as_deref(), Some("b"), "{throws}");
        assert!(failure.message.contains(if throws.contains("while") { "was stopped" } else { "long " }), "{throws}: {}", failure.message);
        assert!(failure.message.chars().count() <= 4096, "{throws}: {}", failure.message.len());
        assert_eq!(rig.user_file("panels/b.error").unwrap().trim_end(), failure.message.trim_end());
    }
}

#[test]
fn check_says_what_the_window_would() {
    let with = |main: &str| format!("import {{ store }} from \"../../lib/store.js\";\n{main}");
    for (main, ok) in [
        (with(&text("fine")).replace("setUi, store }", "setUi }"), true),
        ("export default {};".into(), false),
        ("export default { init() {}, render() {} };".into(), false),
        ("export default () => {};".into(), false),
        // the user's `lib/store.js` is not what the window gives a panel
        (format!("import {{ mine }} from \"../../lib/store.js\";\n{}", text("fine")), false),
    ] {
        let files = [in_slot("one", "work", &main).to_vec(), vec![("lib/store.js".into(), "export const mine = 1;".into())]].concat();
        let mut rig = Rig::new(&[], &files);
        assert_eq!(rig.problems() == json!({}), ok, "{main}: {}", rig.problems());
        let report = Shell::check(rig.defaults.path(), Some(rig.user.path()));
        assert_eq!(report.good.contains(&"ui/panels/one".to_string()), ok, "{main}: {:?}", report.problems);
        // and of the window's own
        let shipped = TempDir::new().unwrap();
        for name in ["lib/store.js", "lib/zustand.js", "layouts/main.json", "keys.json"] {
            write(shipped.path(), &[(name, &fs::read_to_string(format!("{DEFAULTS}/{name}")).unwrap())]);
        }
        for (path, source) in &files[..2] {
            write(shipped.path(), &[(path, source)]);
        }
        assert_eq!(Shell::check(shipped.path(), None).good.contains(&"defaults/panels/one".to_string()), ok, "{main}");
    }
}

#[test]
fn the_guides_examples_work() {
    let guide = fs::read_to_string(format!("{DEFAULTS}/AGENTS.md")).unwrap();
    let examples = |lang: &str| guide.split(&format!("```{lang}\n")).skip(1).map(|rest| rest.split("\n```").next().unwrap().to_string()).collect::<Vec<_>>();
    let (json, js) = (examples("json"), examples("js"));
    let [keys, layout, manifest] = &json[..] else { panic!("{json:?}") };
    let files = [("keys.json", keys), ("layouts/main.json", layout), ("panels/list/panel.json", manifest), ("panels/list/main.js", &js[0])].map(|(name, text)| (name.to_string(), text.clone()));
    let mut rig = Rig::new(&own_panel(), &files);
    rig.full(json!({ "navigation": { "right_open": true }, "desk": { "session": "ses_1" }, "sessions": {} }));
    assert!(rig.tree("list").contains("EmptyState"), "{}", rig.tree("list"));
    rig.delta(2, json!({ "sessions": { "ses_1": session(1, "One") } }));
    assert!(rig.tree("list").contains("StatusPill"), "{}", rig.tree("list"));
    assert_eq!(rig.problems(), json!({}));
}

#[test]
fn a_theme_must_read_in_both_appearances() {
    let shipped = include_str!("../../../../defaults/themes/deckhand.json");
    for appearance in ["light", "dark"] {
        let mut theme: Value = serde_json::from_str(shipped).unwrap();
        theme[appearance]["text"]["primary"] = theme[appearance]["bg"]["base"].clone();
        assert!(crate::shell::check_theme("themes/deckhand", &theme.to_string()).unwrap_err().contains(appearance));
    }
}

#[test]
fn recovery_ignores_personal_shadows_and_refreshes_without_retiring_drafts() {
    let theme = include_str!("../../../../defaults/themes/deckhand.json").replace("\"Deckhand\"", "\"Personal\"");
    let personal = panel("cx.timer.every(20, () => void command({ type: 'setup.open', open: true }));", "text('personal')");
    let mut rig = Rig::new(&[own_panel(), in_slot("jobs", "work", &text("draft"))].concat(), &in_slot("work", "work", &personal));
    rig.cx.advance_clock(Duration::from_millis(100));
    rig.settle();
    let sent = rig.sent();
    assert!(!sent.is_empty());
    rig.edit(&[("themes/deckhand.json", &theme), ("layouts/main.json", r#"{"name":"tiny","root":{"slot":"sidebar"}}"#)]);
    rig.full(json!({"settings":look("deckhand", "light")}));
    let label = |rig: &mut Rig| rig.update(|_, _, cx| cx.kit().theme.label.to_string());
    assert_eq!(label(&mut rig), "Personal");
    let jobs = rig.update(|shell, window, cx| {
        shell.set_ui(Map::from_iter([("job_form".into(), "new unsaved".into())]), cx);
        let jobs = shell.panel_view("jobs").unwrap();
        shell.reset_to_shipped(window, cx);
        jobs
    });
    assert_eq!(label(&mut rig), "Deckhand");
    assert!(rig.tree("work").contains("shipped"));
    rig.cx.advance_clock(Duration::from_millis(100));
    rig.settle();
    assert_eq!(rig.sent(), sent, "no timer runs behind recovery");
    rig.edit(&[("panels/work/main.js", &text("changed"))]);
    rig.full(json!({"settings":look("warm", "dark")}));
    rig.mods(vec![a_mod("tidy", "h", &[("main.js", &text("ordinary"))])]);
    assert!(rig.tree("work").contains("shipped"));
    assert_eq!(label(&mut rig), "Deckhand");
    rig.update(|shell, _, _| {
        assert_eq!(shell.panel_view("jobs").unwrap(), jobs);
        assert_eq!(shell.ui("job_form"), Some(json!("new unsaved")));
        assert_eq!(shell.state()["layout"], "main");
    });
    assert_eq!(rig.user_file("themes/deckhand.json").unwrap(), theme);
}

#[test]
fn recovery_frees_the_keyboard_from_hidden_layers_but_not_the_host_draft() {
    let modal = panel("this.dialog = ui.OverlayState.new('modal'); this.dialog.open(); this.dialog.set_dirty(true);", "ui.FormModal.new(this.dialog, 'Draft')");
    let inline = panel("this.edit = ui.InlineEditState.new('Name', 'mine'); this.edit.edit();", "div()");
    let mut rig = Rig::new(&in_slot("jobs", "work", &modal), &[in_slot("mine", "work", &modal), in_slot("other", "work", &inline)].concat());
    let layers = |rig: &mut Rig| rig.update(|shell, _, cx| shell.overlays().read(cx).stack().layers().iter().map(|l| l.id).collect::<Vec<_>>());
    let before = layers(&mut rig);
    assert_eq!(before.len(), 3);
    rig.update(Shell::reset_to_shipped);
    assert_eq!(layers(&mut rig), [before[0]]);
}
