//! What a mod's script can reach: nothing that is not its own.

use super::*;

/// `main.js` of a mod's pane, over what a mod can import.
fn main(init: &str, body: &str) -> String {
    panel(init, body)
}

/// Runs each line as a mod's `init` and gives what it threw, or what it was.
fn tried(lines: &[&str]) -> (Rig, Vec<String>) {
    let tries: Vec<String> = lines.iter().map(|line| format!("() => {{ {line} }}")).collect();
    let init = format!(
        "this.said = [{}].map((f) => {{ try {{ return 'got ' + String(f()); }} catch (e) {{ return String(e); }} }});",
        tries.join(", ")
    );
    let source = main(&init, "text(`<<${this.said.join('||')}>>`)");
    let mut rig = Rig::new(&[], &[]);
    rig.mods(json!([a_mod("tidy", "h1", &[("main.js", &source)])]));
    let tree = rig.pane("tidy", "main");
    let said = tree.split_once("<<").and_then(|(_, rest)| rest.split_once(">>")).unwrap_or_else(|| panic!("{tree}")).0;
    let said = said.split("||").map(String::from).collect();
    (rig, said)
}

#[test]
fn a_mod_sends_no_command_and_no_other_mods_action() {
    let lines = [
        "return command({ type: 'close_session', session_id: 1 })",
        "return command({ type: 'mod.action', mod_id: 'tidy', action_id: 'x' })",
        "return action('refresh', 'other')",
        "return run('palette')",
        "return deckhand.toast('hello')",
        "return action('')",
    ];
    let (rig, said) = tried(&lines);
    for (line, said) in lines.iter().zip(&said) {
        assert!(said.contains("the mod tidy may not") || said.contains("needs an id"), "{line}: {said}");
    }
    assert_eq!((rig.sent(), rig.host.ran.borrow().len()), (vec![], 0), "nothing reached the core");

    let (rig, _) = tried(&["return action('refresh')", "return action('again', 'tidy')"]);
    let own = |id: &str| json!({ "type": "mod.action", "mod_id": "tidy", "action_id": id });
    assert_eq!(rig.sent(), [own("refresh"), own("again")]);
}

#[test]
fn a_mods_store_has_no_more_than_a_mod_may_see() {
    let own = panel("this.all = watch((s) => s);", "ui.Panel.new().child(text(JSON.stringify(this.all.value))).child(deckhand.ModSlot.new('a', { mod: 'tidy', pane: 'main' }))");
    let mut rig = Rig::new(&in_slot("own", "work", &own), &[]);
    let views = json!({
        "library": { "x": "secret-library" }, "queued_answers": { "x": "secret-answer" }, "service_log": { "x": "secret-log" }, "jobs": { "unread": 3 },
        "files": { "search_results": [{ "text": "secret-hit" }], "changes": { "files": [{ "path": "a.rs", "diff": "secret-diff" }] } },
    });
    rig.full(views.clone());
    let source = main("this.all = watch((s) => s);", "text(JSON.stringify(this.all.value))");
    rig.mods(json!([a_mod("tidy", "h1", &[("main.js", &source)])]));
    assert_eq!(rig.tree("own").matches("secret-").count(), 5, "the window's own panel sees all of it");
    let seen = rig.pane("tidy", "main");
    assert!(seen.contains("unread") && seen.contains("a.rs") && !seen.contains("secret-"), "{seen}");
    // the same of a delta
    rig.delta(2, views);
    rig.delta(3, json!({ "jobs": { "unread": 9 }, "library": { "x": "secret-library-2" } }));
    let seen = rig.pane("tidy", "main");
    assert!(seen.contains(r#"\"unread\":9"#) || seen.contains(r#""unread":9"#), "{seen}");
    assert!(!seen.contains("secret-"), "{seen}");
}

#[test]
fn contexts_share_no_globals() {
    let mark = |name: &str| format!("globalThis.mark = (globalThis.mark ?? '') + '{name}'; store.setState({{ ui: {{ from: '{name}' }} }}); this.from = watch((s) => s.ui.from);");
    let show = "text(`mark ${globalThis.mark} ui ${this.from.value}`)";
    let own = in_slot("own", "work", &main(&mark("own"), show));
    let theirs = in_slot("theirs", "work", &main(&mark("theirs"), show));
    let mut rig = Rig::new(&own, &theirs);
    let (a, b) = (main(&mark("a"), show), main(&mark("b"), show));
    rig.mods(json!([a_mod("a", "h", &[("main.js", &a)]), a_mod("b", "h", &[("main.js", &b)])]));
    for (name, tree) in [("own", rig.tree("own")), ("theirs", rig.tree("theirs")), ("a", rig.pane("a", "main")), ("b", rig.pane("b", "main"))] {
        assert!(tree.contains(&format!("mark {name} ui {name}")), "{name}: {tree}");
    }
}

#[test]
fn a_mod_has_no_way_out_of_its_pane() {
    let lines = [
        "return cx.open_url('https://example.com')",
        "return cx.read_from_clipboard()",
        "return cx.write_to_clipboard('x')",
        "return cx.bind_keys([{ keystroke: 'cmd-q', action: 'x' }])",
        "return window.open_dialog(() => null)",
        "return window.push_toast({ title: 'x' })",
        "return typeof fetch === 'undefined' ? (() => { throw new TypeError('not available') })() : fetch('https://example.com')",
        "return typeof process === 'undefined' ? (() => { throw new TypeError('not available') })() : process.env",
        "return globalThis.eval('1')",
        "return new Function('return 1')()",
        "return ui.CommandPalette.new",
        "return ui.FormModal.new",
        "return deckhand.Surface.new",
        "return deckhand.ModSlot.new",
        "return localStorage.setItem('a', 'b')",
    ];
    let (_, said) = tried(&lines);
    for (line, said) in lines.iter().zip(&said) {
        assert!(!said.starts_with("got "), "{line}: {said}");
    }
    for specifier in ["fs", "node:fs", "child_process", "net", "../../lib/store.js", "/etc/hosts", "https://example.com/x.js"] {
        let source = format!("import * as out from {specifier:?};\n{}", main("", "text('in')"));
        let mut rig = Rig::new(&[], &[]);
        rig.mods(json!([a_mod("tidy", "h", &[("main.js", &source)])]));
        let shown = rig.pane("tidy", "main");
        assert!(shown.starts_with("failed: ") && !shown.contains("Text"), "{specifier}: {shown}");
    }
}

#[test]
fn a_mod_runs_the_bytes_the_core_sent_and_no_others() {
    let source = main("", "text('approved')");
    // on disk where mods live, and in the user's own folder: neither is ever read
    let disk = [("panels/tidy/other.js".to_string(), main("", "text('from disk')"))];
    let mut rig = Rig::new(&[], &disk);
    let mut changed = a_mod("tidy", "h1", &[("main.js", &source)]);
    changed["files"][0]["source"] = json!(main("", "text('swapped')"));
    rig.mods(json!([changed]));
    assert!(rig.pane("tidy", "main").contains("not the file that was approved"));

    rig.mods(json!([a_mod("tidy", "h2", &[("main.js", &source)])]));
    assert!(rig.pane("tidy", "main").contains("approved"));
    let before = rig.update(|shell, _, _| shell.pane("tidy", "main"));
    rig.mods(json!([a_mod("tidy", "h2", &[("main.js", &source)])]));
    let same = |a: &Option<Pane>, b: &Option<Pane>| matches!((a, b), (Some(Pane::View(a)), Some(Pane::View(b))) if a == b);
    assert!(same(&before, &rig.update(|shell, _, _| shell.pane("tidy", "main"))), "the same version runs on");
    // a version that is no longer approved stops, whatever the new one does
    rig.mods(json!([a_mod("tidy", "h3", &[("main.js", "syntax error here")])]));
    assert!(rig.pane("tidy", "main").starts_with("failed: "), "never the old bytes");
    rig.mods(json!([]));
    assert_eq!(rig.pane("tidy", "main"), "none");
    assert_eq!(rig.problems(), json!({}));
}

#[test]
fn a_mod_that_loops_throws_or_hoards_harms_only_itself() {
    let own = in_slot("own", "work", &panel("this.n = watch((s) => s.jobs.unread);", "text(`own ${this.n.value}`).child(ui.Badge.new('x'))"));
    let slot = in_slot("slot", "work", &panel("", "ui.Panel.new().child(deckhand.ModSlot.new('a', { mod: 'bad', pane: 'main' })).child(deckhand.ModSlot.new('b', { mod: 'good', pane: 'main' }))"));
    let good = main("this.n = watch((s) => s.jobs.unread);", "text(`good ${this.n.value}`)");
    let unread = "this.n = watch((s) => s.jobs.unread);";
    for (what, init, body, why) in [
        ("throws in render", unread, "(() => { if (this.n.value > 1) throw new Error('on purpose'); return text('bad') })()", "on purpose"),
        ("throws in init", "throw new Error('on purpose')", "text('bad')", "on purpose"),
        ("loops in render", unread, "(() => { while (this.n.value > 1) {} return text('bad') })()", "was stopped"),
        ("loops in init", "while (true) {}", "text('bad')", "was stopped"),
        ("loops in a regular expression", unread, "(() => { if (this.n.value > 1) /^(a+)+$/.test('a'.repeat(60) + 'b'); return text('bad') })()", "was stopped"),
        ("hoards", "this.all = []; while (true) this.all.push(new Array(100000).fill(this.all.length));", "text('bad')", "memory"),
    ] {
        let mut rig = Rig::new(&[own.clone(), slot.clone()].concat(), &[]);
        let bad = main(init, body);
        rig.full(json!({ "jobs": { "unread": 1 } }));
        let started = std::time::Instant::now();
        rig.mods(json!([a_mod("bad", "h", &[("main.js", &bad)]), a_mod("good", "h", &[("main.js", &good)])]));
        rig.delta(2, json!({ "jobs": { "unread": 2 } }));
        assert!(started.elapsed().as_secs() < 20, "{what}: {:?}", started.elapsed());
        assert!(rig.pane("bad", "main").contains(why), "{what}: {}", rig.pane("bad", "main"));
        assert!(rig.problems()["mod:bad"].as_str().unwrap_or_default().contains(why), "{what}: {}", rig.problems());
        assert!(rig.pane("good", "main").contains("good 2"), "{what}: {}", rig.pane("good", "main"));
        assert!(rig.tree("own").contains("own 2"), "{what}: {}", rig.tree("own"));
    }
}

#[test]
fn a_mod_that_queues_work_without_end_leaves_the_window_its_time() {
    for endless in ["const again = () => Promise.resolve().then(again); again();", "const again = () => setTimeout(again, 0); again();"] {
        let mut rig = Rig::new(&in_slot("own", "work", &panel("this.n = watch((s) => s.jobs.unread);", "ui.Panel.new().child(text(`own ${this.n.value}`)).child(deckhand.ModSlot.new('a', { mod: 'bad', pane: 'main' }))")), &[]);
        // straight to the shell: `run_until_parked` would wait for the end of what has none
        let started = std::time::Instant::now();
        let body = json!({ "mods": [a_mod("bad", "h", &[("main.js", &main(endless, "text('bad')"))])] });
        let shell = rig.shell.clone();
        rig.cx.update_window(rig.window, |_, _, cx| shell.update(cx, |shell, cx| shell.mods_ui_bundle(body, cx))).unwrap();
        let delta = json!({ "rev": 1, "views": { "jobs": { "unread": 5 } } }).to_string();
        rig.cx.update_window(rig.window, |_, _, cx| shell.update(cx, |shell, cx| shell.view_message(true, &delta, cx).map(drop))).unwrap().unwrap();
        rig.cx.update_window(rig.window, |_, window, cx| window.draw(cx).clear(cx)).unwrap();
        assert!(started.elapsed().as_secs() < 5, "{endless}: {:?}", started.elapsed());
        let view = rig.cx.update(|cx| shell.read(cx).panel_view("own"));
        assert!(rig.described(view).contains("own 5"), "{endless}");
    }
}

#[test]
fn a_mod_that_hangs_again_and_again_is_stopped_for_good() {
    let source = main("this.n = watch((s) => s.jobs.unread);", "(() => { while (this.n.value > 0) {} return text('calm') })()");
    let slot = in_slot("slot", "work", &panel("", "deckhand.ModSlot.new('a', { mod: 'bad', pane: 'main' })"));
    let mut rig = Rig::new(&slot, &[]);
    rig.full(json!({ "jobs": { "unread": 0 } }));
    rig.mods(json!([a_mod("bad", "h", &[("main.js", &source)])]));
    assert!(rig.pane("bad", "main").contains("calm"));
    for rev in 2..5 {
        rig.delta(rev, json!({ "jobs": { "unread": rev } }));
    }
    assert!(rig.pane("bad", "main").contains("too long"), "{}", rig.pane("bad", "main"));
    let failures = |rig: &Rig| rig.events.borrow().iter().filter(|event| matches!(event, ShellEvent::ScriptFailed(failure) if failure.origin == Origin::Mod("bad".into()))).count();
    let before = failures(&rig);
    assert_eq!(before, 3);
    rig.delta(9, json!({ "jobs": { "unread": 99 } }));
    assert_eq!(failures(&rig), before, "it does not run any more");
    rig.mods(json!([a_mod("bad", "h2", &[("main.js", &main("", "text('mended')"))])]));
    assert!(rig.pane("bad", "main").contains("mended"));
}
