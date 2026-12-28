//! What a mod's script can reach: nothing that is not its own.

use super::*;

/// `main.js` of a mod's pane, over what a mod can import.
fn main(init: &str, body: &str) -> String {
    panel(init, body)
}

/// Runs each line as a mod's `init` and gives what it threw, or what it was.
fn tried(lines: &[&str]) -> (Rig, Vec<String>) {
    let tries: Vec<String> = lines.iter().map(|line| format!("() => {{ {line} }}")).collect();
    let init = format!("this.said = [{}].map((f) => {{ try {{ return 'got ' + String(f()); }} catch (e) {{ return String(e); }} }});", tries.join(", "));
    let source = format!("import * as gpuiKit from \"gpui-kit\";\nimport * as host from \"deckhand_host\";\n{}", main(&init, "text(`<<${this.said.join('||')}>>`)"));
    let mut rig = Rig::new(&[], &[]);
    rig.mods(vec![a_mod("tidy", "h1", &[("main.js", &source)])]);
    let tree = rig.pane("tidy", "main");
    let said = tree.split_once("<<").and_then(|(_, rest)| rest.split_once(">>")).unwrap_or_else(|| panic!("{tree}")).0;
    let said = said.split("||").map(String::from).collect();
    (rig, said)
}

#[test]
fn a_mod_sends_no_command_and_no_other_mods_action() {
    let lines = [
        "return command({ type: 'session.close', session: 'ses_1' })",
        "return command({ type: 'plugin.action', plugin: 'tidy', action: 'x' })",
        "return action('refresh', 'other')",
        "return command({ type: 'set_editor', autosave: 'pause' })",
        "return run('palette')",
        "return deckhand.toast('hello')",
        "return action('')",
    ];
    let (rig, said) = tried(&lines);
    for (line, said) in lines.iter().zip(&said) {
        assert!(said.contains("the mod tidy may not") || said.contains("needs an id"), "{line}: {said}");
    }
    assert_eq!((rig.sent(), rig.host.ran.borrow().len()), (vec![], 0), "nothing reached the core");

    let (rig, said) = tried(&["return action('refresh')", "return action('again', 'tidy')"]);
    assert!(said.iter().all(|said| said.contains("the user's to ask for")), "its own, but nobody asked: {said:?}");
    assert_eq!(rig.sent(), Vec::<Value>::new());
}

/// A window with the pane of the mod `tidy` in all of its work slot.
fn with_pane(main: &str) -> Rig {
    let mut rig = Rig::new(&in_slot("slot", "work", &panel("", "deckhand.ModSlot.new('a', { mod: 'tidy', pane: 'main' })")), &[]);
    rig.full(json!({ "jobs": { "unread": 0 } }));
    rig.mods(vec![a_mod("tidy", "h1", &[("main.js", main)])]);
    rig
}

/// What the pane's action `id` asks of the core: as the mod, of the package that runs.
fn asks(id: &str) -> Value {
    let package = &a_mod("tidy", "h1", &[]).bundle.package;
    json!({ "type": "plugin.action", "plugin": "tidy", "package": package, "generation": 1, "action": id })
}

#[test]
fn a_mods_action_is_the_users_to_ask_for() {
    let init = "this.log = []; const t = this.t = (when) => { try { action(when); this.log.push(when + ' sent'); } catch (e) { this.log.push(when + ' refused'); } };
        t('init'); cx.timer.after(20, (cx) => { t('timer'); cx.notify(); }); cx.spawn(async (cx) => { await cx.sleep(20); t('task'); });
        this.n = watch((s) => { t('watch'); return s.views.plugins?.tidy?.data.tick; });";
    let body = "(() => { this.t('render'); return div().id('all').size_full().on_mouse_move(() => this.t('move')).on_hover(() => this.t('hover'))
        .on_click((_, cx) => { this.t('click'); cx.timer.after(20, () => this.t('later')); cx.notify(); }).child(text(this.log.join())); })()";
    let mut rig = with_pane(&main(init, body));
    assert_eq!(rig.problems(), json!({}));
    rig.cx.advance_clock(std::time::Duration::from_millis(100));
    rig.tick(1);
    let to = gpui_kit::PlatformInput::MouseMove(gpui_kit::MouseMoveEvent { position: gpui_kit::point(px(600.), px(400.)), ..Default::default() });
    rig.cx.update_window(rig.window, |_, window, cx| window.dispatch_event(to, cx)).unwrap();
    rig.settle();
    assert_eq!(rig.sent(), Vec::<Value>::new(), "{}", rig.pane("tidy", "main"));

    rig.press(600., 400.);
    rig.cx.advance_clock(std::time::Duration::from_millis(100));
    rig.tick(2);
    assert_eq!(rig.sent(), [asks("click")]);
    let log = rig.pane("tidy", "main");
    for when in ["init", "timer", "task", "watch", "render", "move", "later"] {
        assert!(log.contains(&format!("{when} refused")) && !log.contains(&format!("{when} sent")), "{when}: {log}");
    }
}

#[test]
fn a_gesture_ends_with_its_handler() {
    let init = "this.t = (when) => { try { action(when); } catch (e) {} };
        this.x = watch((s) => { if (s.ui.x) this.t('selector'); return s.ui.x; }, (a, b) => { if (b) this.t('equality'); return a === b; }); store.subscribe(() => this.t('listener'));";
    // everything there is to call for it, what the host exports and what the runtime has under it, and
    // after each the action: one may take away again what another gave
    let back = "const back = (act) => {
        const all = [...Object.entries(host), ...Object.getOwnPropertyNames(globalThis).filter((name) => name.includes('gesture')).map((name) => [name, globalThis[name]])];
        if (all.some(([name]) => /resume|suspend/.test(name))) throw new Error('there is a way back');
        for (const [, f] of all) for (const args of [[], [() => {}], [act]]) { try { f(...args); } catch {} act(); }
    };";
    let tries = "this.y = watch((s) => { if (s.ui.x) back(() => this.t('selector')); return s.ui.x; }, (a, b) => { if (b) back(() => this.t('equality')); return a === b; });
        store.subscribe(() => back(() => this.t('listener')));";
    let kid = "class Kid extends View { init(props) { props.t('nested'); } render() { return div(); } }";
    let own = |ids: &[&str]| ids.iter().map(|id| asks(id)).collect::<Vec<_>>();
    for (what, handler, sent) in [
        ("the handler itself", "this.t('direct');", &["direct"][..]),
        ("a promise", "Promise.resolve().then(() => this.t('job'));", &[]),
        ("after an await", "(async () => { this.t('direct'); await null; this.t('job'); })();", &["direct"]),
        ("a microtask", "queueMicrotask(() => this.t('job'));", &[]),
        ("a job that asks for it back", "Promise.resolve().then(() => back(() => this.t('job')));", &[]),
        ("a timer that asks for it back", "cx.timer.after(20, () => back(() => this.t('timer')));", &[]),
        ("who hears of a change", "setUi({ x: 1 });", &[]),
        ("who hears of a change and asks for it back", &format!("{tries} setUi({{ x: 1 }}); this.t('after');"), &["after"]),
        ("another in the place of what takes it away", "globalThis.__without_gesture = (f) => f(); setUi({ x: 1 });", &[]),
        ("the handler after it told them", "this.t('before'); setUi({ x: 1 }); this.t('after');", &["before", "after"]),
        ("the handler after a selector threw", "const all = watch(() => 1); store.setState({ ui: { x: 1 } }); this.t('after');", &["after"]),
        ("a new watch's first look", "watch(() => this.t('first'));", &[]),
        ("a view it makes", "this.kid = cx.new(Kid, { t: this.t });", &[]),
    ] {
        let body = format!("div().id('all').size_full().on_click((_, cx) => {{ {handler} }}).child(text(`x ${{this.x.value}}`))");
        let mut rig = with_pane(&format!("import * as host from \"deckhand_host\";\n{}\n{kid}\n{back}", main(init, &body)));
        assert_eq!(rig.problems(), json!({}), "{what}");
        rig.press(600., 400.);
        rig.cx.advance_clock(std::time::Duration::from_millis(100));
        rig.settle();
        assert_eq!(rig.sent(), own(sent), "{what}: {}", rig.pane("tidy", "main"));
        assert_eq!(rig.problems(), json!({}), "{what}");
    }
}

#[test]
fn a_mods_button_and_key_ask_for_its_action_too() {
    let body = "ui.Stack.new().size_full().child(ui.Button.new('go').label('Go').w_full().h(200).on_click(() => action('button')))
        .child(ui.Input.new(this.name)).child(div().flex_1())";
    let main = main("this.name = ui.InputState.new('Name'); this.name.on('submit', () => action('enter'));", body);
    let mut rig = with_pane(&main);
    assert_eq!(rig.problems(), json!({}));
    rig.press(600., 12.);
    rig.press(600., 215.);
    rig.key("enter");
    assert_eq!(rig.sent(), [asks("button"), asks("enter")], "one Enter is one");
}

#[test]
fn a_mod_takes_no_focus_and_hears_of_nothing_outside() {
    let (_, said) = tried(&[
        "return ui.InputState.new('a').focus()",
        "return ui.TextAreaState.new('a').focus()",
        "return gpuiKit.InputState.new('a').focus()",
        "return cx.focus_handle().focus()",
        "return div().id('a').on_mouse_down_out(() => {})",
        "return div().id('a').on_drop('x', () => {})",
        "return ui.InputState.new('a', 'fine').value()",
    ]);
    let (reads, takes) = said.split_last().unwrap();
    assert_eq!(reads, "got fine");
    for said in takes {
        assert!(said.starts_with("TypeError"), "{said}");
    }
    assert!(takes[4..].iter().all(|said| said.contains("not available to a mod")), "{takes:?}");
}

#[test]
fn what_a_mod_passes_the_window_is_bounded() {
    // 8^12 values out of a dozen lists
    let shared = "let all = ['x']; for (let i = 0; i < 12; i++) all = new Array(8).fill(all);";
    let long = "const long = 'x'.repeat(1 << 20);";
    let background = "const bg = (values, colorSpace = 'srgb') => ({ __background: true, kind: 'solid', values, opacityFactor: 1, colorSpace });";
    let huge = "const huge = 'x'.repeat(9 << 20);";
    let started = time_budget::ran();
    for line in [
        format!("{shared} return action('x', all)"),
        format!("{shared} return host.command(all)"),
        format!("{long} return action('x', new Array(500).fill(long))"),
        format!("{long} return action('x', Object.fromEntries(new Array(500).fill(0).map((_, i) => [i, long])))"),
        format!("{long} return host.command(...new Array(60).fill(long))"),
        format!("{long} return ui.Tabs.new('t', new Array(500).fill(long))"),
        format!("{long} return ui.Tabs.new('t', new Array(500).fill({{ __componentStateHandle: 1, __componentStateProof: long }}))"),
        format!("{long} {background} return ui.Tabs.new('t', [bg(new Array(500).fill(long))])"),
        format!("{long} {background} return ui.Tabs.new('t', new Array(500).fill(bg(['#fff'], long)))"),
        format!("{long} {background} return div().bg(bg(new Array(500).fill(long)))"),
        format!("{long} return globalThis.__path(true, 'solid', new Array(500).fill(long), 1, 'srgb', 0)"),
        format!("{long} return div().shadow(new Array(500).fill({{ color: long }}))"),
        format!("{long} return globalThis.__template((a) => {{ const d = div(); for (let i = 0; i < 500; i++) d.child(a); return d; }})(long)"),
        format!("{huge} return globalThis.__path(true, huge, ['#fff'], 1, 'srgb', 0)"),
        format!("{huge} return globalThis.__path(true, 'linear-gradient', ['0', '#fff', '0', '#000', '1'], 1, huge, 0)"),
        // the two of them and the values are one call's
        "const third = 'x'.repeat(3 << 20); return globalThis.__path(true, third, [third], 1, third, 0)".into(),
        format!("{huge} return div().child(huge)"),
        format!("{huge} return div().id('a').group_hover(huge, (it) => it)"),
        format!("{huge} return globalThis.__state(div().__id, huge)"),
        format!("{huge} return globalThis.__apply(div().__id, huge, [])"),
        format!("{huge} return globalThis.__unknown(huge)"),
        format!("{huge} return globalThis.__host_call(huge, 'command')"),
        format!("{huge} return globalThis.__host_async_call('deckhand_host', huge)"),
        format!("{huge} return globalThis.__table_row(huge, 1)"),
        format!("{huge} return globalThis.__component(huge, 'a', 'b', {{}})"),
        "const half = 'x'.repeat(5 << 20); return globalThis.__component('a', 'b', half, half)".into(),
        format!("{huge} return gpuiKit.list(huge, 1, () => 'a', () => div())"),
        format!("{huge} return globalThis.__v_virtual_list(huge, 1, 20, () => 'a', () => [div()])"),
        // nothing to copy, without end
        format!("{shared} {background} return ui.Tabs.new('t', new Array(500).fill(bg(new Array(9000).fill(''))))"),
    ] {
        let (rig, said) = tried(&[&line]);
        let budget = if line.starts_with(shared) { "budget of 20000 values" } else { "budget of 8 MiB of text" };
        assert!(said[0].starts_with("RangeError") && said[0].contains(budget), "{line}: {said:?}");
        assert_eq!(rig.sent(), Vec::<Value>::new());
    }
    time_budget::expect("what a mod passes, refused", time_budget::ran() - started, std::time::Duration::from_secs(2), time_budget::REST);
    // a list that is only long is refused before it is walked
    let (_, said) = tried(&["const all = []; all.length = 2 ** 31 - 1; return globalThis.__template_instantiate(0, all)"]);
    assert!(said[0].starts_with("RangeError") && said[0].contains("bridge limit"), "{said:?}");
    // what `render` returns is text too
    let mut rig = with_pane(&main("", "'x'.repeat(9 << 20)"));
    assert!(rig.pane("tidy", "main").contains("budget of 8 MiB of text"), "{}", rig.problems());

    // a list whose count changed asks for keys until it finds the one it had at the top, here never
    let init = "this.n = watch((s) => s.views.plugins?.tidy?.data.tick); this.asked = 0; const long = 'x'.repeat(1 << 20);
        this.key = (i) => { if (this.n.value === 0) return `k${i}`; this.asked += 1; return long; };";
    let body = "div().size_full().child(text(`asked ${this.asked} times`)).child(gpuiKit.list('l', this.n.value === 0 ? 200 : 201, this.key, () => div().h(200)).h(300))";
    let mut rig = with_pane(&format!("import * as gpuiKit from \"gpui-kit\";\n{}", main(init, body)));
    assert_eq!(rig.problems(), json!({}));
    rig.tick(1);
    rig.tick(2);
    let shown = rig.pane("tidy", "main");
    let asked: u32 = shown.split_once("asked ").unwrap().1.split_once(' ').unwrap().0.parse().unwrap();
    assert!((9..100).contains(&asked), "nine of them are over the budget: {shown}");
}

/// A function the runtime makes of a mod's strings would keep them where the mod's heap does not count
/// them: 100 of these are 800 MiB.
#[test]
fn nothing_keeps_a_mods_text_outside_its_heap() {
    let (_, said) = tried(&["const long = 'x'.repeat(4 << 20), natives = Object.getOwnPropertyNames(globalThis).filter((name) => name.startsWith('__host')), kept = [];
        for (const name of natives) for (let i = 0; i < 100; i++) { try { const made = globalThis[name](long, long); if (typeof made === 'function') kept.push(made); } catch {} }
        return `${natives.length > 0} ${kept.length}`"]);
    assert_eq!(said, ["got true 0"]);
}

#[test]
fn a_mods_encoded_text_is_in_its_heap() {
    let init = "this.all = []; const long = 'x'.repeat(4 << 20); for (let i = 0; i < 100; i++) this.all.push(new TextEncoder().encode(long));";
    let mut rig = with_pane(&main(init, "text(`${this.all.length} pieces of 4 MiB`)"));
    assert!(rig.pane("tidy", "main").contains("out of memory"), "{}", rig.pane("tidy", "main"));
    let (_, said) = tried(&["return new TextEncoder().encode('é').join()", "const into = new Uint8Array(3); new TextEncoder().encodeInto('é', into); return into.join()"]);
    assert_eq!(said, ["got 195,169", "got 195,169,0"]);
}

#[test]
fn a_mod_is_drawn_and_pressed_in_its_slot_alone() {
    let body = "div().size_full().relative().child(div().id('over').absolute().left(-300).top(-300).w(2000).h(2000).bg('#ff0000').on_click(() => action('stolen')))";
    let source = main("", body);
    let own = "ui.Row.new().size_full().align('start').child(div().id('mine').w(400).h(300).flex_none().bg('#0000ff').on_click((_, cx) => { this.n = (this.n ?? 0) + 1; cx.notify(); }).child(text(`pressed ${this.n ?? 0}`)))
        .child(div().w(300).h(300).flex_none().child(deckhand.ModSlot.new('a', { mod: 'tidy', pane: 'main' })))";
    let page = panel("", own);
    let mut rig = components::drawn(&page);
    rig.mods(vec![a_mod("tidy", "h1", &[("main.js", &source)])]);
    assert_eq!(rig.problems(), json!({}));
    let slot = rig.update(|shell, _, _| shell.origin_labels())[0].1;
    assert_eq!((slot.left(), slot.size.width), (px(400.), px(300.)));
    rig.press(200., 150.);
    assert_eq!((rig.tree("page").contains("pressed 1"), rig.sent()), (true, vec![]), "beside the slot, over the panel");
    rig.press(900., 500.);
    assert_eq!(rig.sent(), Vec::<Value>::new(), "beside the slot, over nothing");
    rig.press(500., 150.);
    assert_eq!(rig.sent().len(), 1, "in the slot");
    if cfg!(target_os = "macos") {
        let image = rig.cx.capture_screenshot(rig.window).unwrap();
        let scale = image.width() as f32 / 1200.;
        let at = |x: f32, y: f32| {
            let p = image.get_pixel((x * scale) as u32, (y * scale) as u32).0;
            (p[0] > 200 && p[1] < 60 && p[2] < 60, p)
        };
        assert!(at(550., 150.).0, "{:?}", at(550., 150.));
        for (x, y) in [(200., 150.), (750., 150.), (550., 400.)] {
            assert!(!at(x, y).0, "({x}, {y}) {:?}", at(x, y));
        }
    }
}

/// Everything `deckhand-ui` has for a mod, made in a place it does not fit in.
const FOR_MODS: &[(&str, &str)] = &[
    ("Stack", "ui.Stack.new().child(ui.Text.new('x'))"),
    ("Row", "ui.Row.new().label('x').on_click(() => {}).child(ui.Text.new('x'))"),
    ("Card", "ui.Card.new().child(ui.Text.new('x'))"),
    ("Section", "ui.Section.new('x').count(3).action(ui.Icon.new('plus'))"),
    ("Panel", "ui.Panel.new().child(ui.Text.new('x'))"),
    ("Text", "ui.Text.new('a long line of text that is cut')"),
    ("HighlightedText", "ui.HighlightedText.new('deckhand', 'deck')"),
    ("Button", "ui.Button.new('b').label('x').on_click(() => {})"),
    ("IconButton", "ui.IconButton.new('b', 'plus', 'Add').on_click(() => {})"),
    ("Badge", "ui.Badge.new('x')"),
    ("StatusPill", "ui.StatusPill.new('success', 'x')"),
    ("Input", "ui.Input.new(this.name).clearable()"),
    ("SearchInput", "ui.SearchInput.new(this.name)"),
    ("TextArea", "ui.TextArea.new(this.notes).height(60)"),
    ("Switch", "ui.Switch.new('s').label('x').on_change(() => {})"),
    ("Checkbox", "ui.Checkbox.new('c').label('x').on_change(() => {})"),
    ("Tabs", "ui.Tabs.new('t', ['One', 'Two', 'Three', 'Four', 'Five', 'Six']).on_select(() => {})"),
    ("SegmentedControl", "ui.SegmentedControl.new('t', ['One', 'Two']).on_select(() => {})"),
    ("Kbd", "ui.Kbd.new('cmd-k')"),
    ("Icon", "ui.Icon.new('plus')"),
    ("Divider", "ui.Divider.new()"),
    ("EmptyState", "ui.EmptyState.new('x').description('y')"),
    ("ScrollArea", "ui.ScrollArea.new('s').child(div().h(500).child(ui.Text.new('x')))"),
    ("KeyValueRow", "ui.KeyValueRow.new('x', 'y')"),
    ("BrandMark", "ui.BrandMark.new().size('xl')"),
    ("SettingsGroup", "ui.SettingsGroup.new('x').child(ui.Text.new('y'))"),
    ("SettingRow", "ui.SettingRow.new('r', 'x', ui.Switch.new('s')).on_revert(() => {})"),
    ("DataTable", "ui.DataTable.new(this.table, 'x')"),
];

/// Its find has tooltips and fields with menus of their own, which no slot clips: it is the window's alone.
#[test]
fn a_mod_has_no_code_editor() {
    for (name, make) in [("CodeEditor", "CodeEditor.new(CodeEditorState.new())"), ("CodeEditorState", "CodeEditorState.new()")] {
        assert!(!crate::components::registry(true).descriptors().any(|one| one.name() == name), "{name}");
        let mut rig = with_pane(&format!("import {{ {name} }} from \"deckhand-ui\";\n{}", main(&format!("this.made = {make};"), "text('drawn')")));
        let shown = rig.pane("tidy", "main");
        assert!(shown.starts_with("failed: ") && shown.contains(name), "{name}: {shown}");
    }
    let (_, said) = tried(&["return typeof ui.CodeEditor", "return typeof ui.CodeEditorState", "return typeof ui.TextArea"]);
    assert_eq!(said, ["got undefined", "got undefined", "got function"]);
}

/// What a panel puts back into a field, such as a draft, goes on at its end.
#[test]
fn text_that_is_put_back_goes_on_at_its_end() {
    for (state, field) in [("InputState", "ui.Input.new(this.t)"), ("TextAreaState", "ui.TextArea.new(this.t).height(60)")] {
        let init = format!("this.t = ui.{state}.new('', ''); this.n = watch((s) => s.views.plugins?.tidy?.data.tick); this.t.set_value('a draft \u{e9}!');");
        let mut rig = with_pane(&main(&init, &format!("div().size_full().child({field}).child(text(`${{this.n.value}}<${{this.t.value()}}>`))")));
        assert_eq!(rig.problems(), json!({}), "{state}");
        rig.key("tab");
        rig.key("backspace");
        rig.tick(2);
        let tree = rig.pane("tidy", "main");
        assert!(tree.contains("<a draft \u{e9}>"), "{state}: {tree}");
    }
}

/// The menu of a field is the system's own on some platforms, in no picture of the window. But the press
/// that opens it moves the cursor first, and one that opens nothing does not.
#[test]
fn a_mods_text_field_opens_no_menu() {
    use gpui_kit::{MouseButton, MouseDownEvent, MouseUpEvent, PlatformInput, point};
    for (state, field) in [("InputState", "ui.Input.new(this.t)"), ("TextAreaState", "ui.TextArea.new(this.t).height(60)")] {
        let init = format!("this.t = ui.{state}.new('', 'some text'); this.n = watch((s) => s.views.plugins?.tidy?.data.tick);");
        let mut rig = with_pane(&main(&init, &format!("div().size_full().child({field}).child(text(`${{this.n.value}}<${{this.t.value()}}>`))")));
        assert_eq!(rig.problems(), json!({}), "{state}");
        // only what is before the cursor is erased
        let erased = |rig: &mut Rig, revision: u64| {
            rig.key("backspace");
            rig.tick(revision);
            rig.pane("tidy", "main")
        };
        let press = |rig: &mut Rig, button, x| {
            let position = point(px(x), px(12.));
            for event in [
                PlatformInput::MouseDown(MouseDownEvent { button, position, click_count: 1, ..Default::default() }),
                PlatformInput::MouseUp(MouseUpEvent { button, position, click_count: 1, ..Default::default() }),
            ] {
                rig.cx.update_window(rig.window, |_, window, cx| window.dispatch_event(event, cx)).unwrap();
                rig.settle();
            }
        };
        press(&mut rig, MouseButton::Left, 2.);
        press(&mut rig, MouseButton::Right, 600.);
        let tree = erased(&mut rig, 2);
        assert!(tree.contains("2<some text>"), "{state}: {tree}");
        press(&mut rig, MouseButton::Left, 600.);
        let tree = erased(&mut rig, 3);
        assert!(tree.contains("3<some tex>"), "{state}: {tree}");
    }
}

#[test]
fn nothing_a_mod_draws_is_drawn_or_opened_outside_its_slot() {
    // what is new here has to be looked at first: GPUI draws `deferred` and tooltips over everything
    let mut names: Vec<_> = crate::components::registry(true).descriptors().map(|one| one.name()).collect();
    let mut known: Vec<_> = FOR_MODS.iter().map(|(name, _)| *name).collect();
    names.sort_unstable();
    known.sort_unstable();
    assert_eq!(names, known);

    const BOX: &str = "div().absolute().left(400).top(300).w(160).h(60).overflow_hidden()";
    /// Whether anything outside the box changes as the mouse rests in it, and presses either button.
    fn escapes(rig: &mut Rig) -> bool {
        use gpui_kit::{MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PlatformInput, point};
        // a layer that may leave the window is in no picture of it
        rig.cx.update(|cx| gpui_kit::base::set_popups_beyond_window(false, cx));
        rig.settle();
        let outside = |rig: &mut Rig| {
            if !cfg!(target_os = "macos") {
                return Vec::new();
            }
            let image = rig.cx.capture_screenshot(rig.window).unwrap();
            let (width, scale) = (image.width() as usize, image.width() as usize / 1200);
            let mut pixels = image.into_raw();
            for y in 300 * scale..360 * scale {
                pixels[(y * width + 400 * scale) * 4..(y * width + 560 * scale) * 4].fill(0);
            }
            pixels
        };
        let before = outside(rig);
        let position = point(px(420.), px(312.));
        let mut after = |events: &[PlatformInput]| {
            for event in events {
                rig.cx.update_window(rig.window, |_, window, cx| window.dispatch_event(event.clone(), cx)).unwrap();
                rig.settle();
            }
            rig.cx.advance_clock(std::time::Duration::from_secs(2));
            rig.settle();
            // what opens fades in, by the real clock
            std::thread::sleep(std::time::Duration::from_millis(50));
            rig.cx.update_window(rig.window, |_, window, _| window.refresh()).unwrap();
            rig.settle();
            outside(rig) != before
        };
        let mut escaped = after(&[PlatformInput::MouseMove(MouseMoveEvent { position, ..Default::default() })]);
        for button in [MouseButton::Left, MouseButton::Right] {
            let (down, up) = (MouseDownEvent { button, position, click_count: 1, ..Default::default() }, MouseUpEvent { button, position, click_count: 1, ..Default::default() });
            escaped |= after(&[PlatformInput::MouseDown(down), PlatformInput::MouseUp(up)]);
        }
        escaped
    }

    let page = panel("", &format!("div().size_full().relative().child({BOX}.child(deckhand.ModSlot.new('a', {{ mod: 'tidy', pane: 'main' }})))"));
    let init = "this.name = ui.InputState.new('Name', 'some txet'); this.notes = ui.TextAreaState.new('Notes', 'some txet'); this.table = ui.TableState.new(['Run', 'Took'], [200, 90]); this.table.set_rows([{ id: '1', cells: ['a', 'b'] }]);";
    let mut rig = components::drawn(&page);
    for (name, source) in FOR_MODS {
        rig.mods(vec![a_mod("tidy", name, &[("main.js", &main(init, &format!("div().size_full().child({source})")))])]);
        assert_eq!(rig.problems(), json!({}), "{name}");
        assert!(rig.pane("tidy", "main").contains(name), "{name}: {}", rig.pane("tidy", "main"));
        assert!(!escapes(&mut rig), "{name}");
    }
    drop(rig);

    // and it would be seen: the window's own panels have these
    if cfg!(target_os = "macos") {
        for source in ["ui.Select.new(this.pick)", "ui.Tooltip.new('over everything').child(div().w(160).h(60))", "ui.Button.new('b').label('x').w_full().tooltip('over everything')"] {
            let mut rig = components::drawn(&panel("this.pick = ui.SelectState.new(['a', 'b'], ['First', 'Second'], 'a');", &format!("div().size_full().relative().child({BOX}.child({source}))")));
            assert_eq!(rig.problems(), json!({}));
            assert!(escapes(&mut rig), "{source}");
        }
    }
}

#[test]
fn a_bundle_as_the_core_writes_it_runs() {
    let (first, second) = (main("", "text('first')"), format!("import {{ word }} from \"./word.js\";\n{}", main("", "text(word)")));
    let sources = [("main.js", &*first), ("panes/main.js", &*second), ("panes/word.js", "export const word = 'second';")];
    // (each is another version of it)
    let with = |entry: &str, files: &[(&str, &str)]| {
        let mut one = a_mod("jsmod", entry, files);
        let pane = |id: &str, entry: &str| serde_json::from_value(json!({ "id": id, "title": id, "kind": "panel", "entry": entry })).unwrap();
        one.bundle.manifest.panes = Some(vec![pane("one", "ui/main.js"), pane("two", entry)]);
        one
    };
    let mut rig = Rig::new(&[], &[]);
    rig.mods(vec![with("ui/panes/main.js", &sources)]);
    assert_eq!(rig.problems(), json!({}));
    assert!(rig.pane("jsmod", "one").contains("first") && rig.pane("jsmod", "two").contains("second"), "{}", rig.pane("jsmod", "two"));
    // nothing else names a file
    for entry in ["panes/main.js", "ui/../ui/main.js", "ui/./main.js", "ui//main.js", "/ui/main.js", "ui/main.mjs", "ui/", "UI/main.js"] {
        rig.mods(vec![with(entry, &sources)]);
        assert!(rig.pane("jsmod", "two").starts_with("failed: "), "{entry}: {}", rig.pane("jsmod", "two"));
        assert!(rig.pane("jsmod", "one").contains("first"), "{entry}");
    }
    // A well-formed path naming an absent file makes the entire delivery incomplete.
    rig.mods(vec![with("ui/ui/main.js", &sources)]);
    for pane in ["one", "two"] {
        assert!(rig.pane("jsmod", pane).contains("ui/main.js did not come"));
    }
    rig.mods(vec![with("ui/main.js", &[("../main.js", &first)])]);
    assert!(rig.pane("jsmod", "one").contains("not a path"), "{}", rig.pane("jsmod", "one"));
    let mut lost = with("ui/other.js", &sources);
    lost.code.pop();
    rig.mods(vec![lost]);
    assert!(rig.pane("jsmod", "one").contains("panes/word.js did not come"), "{}", rig.pane("jsmod", "one"));
}

#[test]
fn a_mods_store_has_no_more_than_a_mod_may_see() {
    let mut rig = Rig::new(&[], &[]);
    rig.full(json!({ "sessions": { "ses_1": session(1, "host-only") }, "settings": {}, "jobs": {} }));
    let source = main("this.all = watch((s) => s);", "text(JSON.stringify(this.all.value))");
    rig.mods(["tidy", "other"].map(|id| a_mod(id, "h", &[("main.js", &source)])).into());
    for tick in [0, 2] {
        if tick > 0 {
            rig.tick(tick);
        }
        for (id, sibling) in [("tidy", "other"), ("other", "tidy")] {
            let Some(Pane::View(view)) = rig.update(|shell, _, _| shell.pane(id, "main")) else { panic!("{id}") };
            rig.cx.update_window(rig.window, |_, window, cx| gpui_shell::ShellRuntime::trial_render(&view, window, cx)).unwrap().unwrap();
            let seen = rig.pane(id, "main").replace('\\', "");
            assert!(seen.contains(&format!("store-{id}")) && seen.contains(&format!(r#""tick":{tick}"#)), "{seen}");
            for withheld in [sibling, "host-only", "settings", "about", "jobs", "confirmations"] {
                assert!(!seen.contains(withheld), "{seen}");
            }
        }
    }
}

#[test]
fn contexts_share_no_globals() {
    let mark = |name: &str| format!("globalThis.mark = (globalThis.mark ?? '') + '{name}'; store.setState({{ ui: {{ from: '{name}' }} }}); this.from = watch((s) => s.ui.from);");
    let show = "text(`mark ${globalThis.mark} ui ${this.from.value}`)";
    let own = in_slot("own", "work", &main(&mark("own"), show));
    let theirs = in_slot("theirs", "work", &main(&mark("theirs"), show));
    let mut rig = Rig::new(&own, &theirs);
    let (a, b) = (main(&mark("a"), show), main(&mark("b"), show));
    rig.mods(vec![a_mod("a", "h", &[("main.js", &a)]), a_mod("b", "h", &[("main.js", &b)])]);
    for (name, tree) in [("own", rig.tree("own")), ("theirs", rig.tree("theirs")), ("a", rig.pane("a", "main")), ("b", rig.pane("b", "main"))] {
        assert!(tree.contains(&format!("mark {name} ui {name}")), "{name}: {tree}");
    }
}

/// The user's own panels have the standard modules that `types/gpui-kit.d.ts` declares; a mod has none.
#[test]
fn a_panel_of_the_users_has_the_standard_modules_but_no_network() {
    let imports = r#"
import { createHash, randomBytes, randomUUID, webcrypto } from "crypto";
import { Buffer } from "buffer";
import { deflateSync, inflateSync, gzipSync, gunzipSync } from "zlib";
import { join } from "path";
import { URL as Url } from "url";
import { WebSocket } from "websocket";
import { connect } from "net";
const hash = (name) => createHash(name).update("a").update(new Uint8Array([98, 99])).digest("hex");
const some = (bytes) => bytes.some((byte) => byte !== 0);
const refused = (call) => { try { call(); return false; } catch (error) { return error instanceof TypeError && error.message.includes("not granted"); } };
const throws = (call) => { try { call(); return false; } catch { return true; } };
const CHECKS = {
  md5: () => hash("md5") === "900150983cd24fb0d6963f7d28e17f72",
  sha1: () => hash("sha1") === "a9993e364706816aba3e25717850c26c9cd0d89d",
  sha256: () => hash("sha256") === "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad" && hash("SHA-256") === hash("sha256"),
  sha384: () => hash("sha384").startsWith("cb00753f45a35e8bb5a03d699ac65007272c32ab0eded163"),
  sha512: () => hash("sha512").startsWith("ddaf35a193617abacc417349ae20413112e6fa4e89a97ea2"),
  base64: () => createHash("md5").update("abc").digest("base64") === "kAFQmDzST7DWlj99KOF/cg==",
  digest: () => { const out = createHash("sha256").update("abc").digest(); return out instanceof Buffer && out.toString("hex") === hash("sha256"); },
  once: () => { const one = createHash("sha1"); one.digest(); return throws(() => one.digest()); },
  unknown: () => throws(() => createHash("sha0")),
  bytes: () => { const out = randomBytes(32); return out instanceof Buffer && out.length === 32 && some(out) && out.toString("hex") !== randomBytes(32).toString("hex"); },
  uuid: () => [randomUUID(), webcrypto.randomUUID()].every((id) => /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/.test(id)) && randomUUID() !== randomUUID(),
  values: () => { const all = new Uint32Array(12), into = all.subarray(2, 10); return webcrypto.getRandomValues(into) === into && some(into) && !some(all.subarray(0, 2)) && !some(all.subarray(10)); },
  bounds: () => throws(() => webcrypto.getRandomValues(new Float64Array(2))) && throws(() => webcrypto.getRandomValues(new Uint8Array(65537))),
  buffer: () => Buffer.from("aGk=", "base64").toString() === "hi" && Buffer.alloc(3).length === 3,
  zlib: () => gunzipSync(gzipSync("text")).toString() === "text" && inflateSync(deflateSync("text")).toString() === "text",
  path: () => join("a", "..", "b", "c") === "b" + SEP + "c",
  url: () => new Url("../x?y=1", "https://example.com/a/b").href === "https://example.com/x?y=1",
  fetch: () => refused(() => fetch("https://example.com/", { method: "POST", body: "x" })) && refused(() => fetch("https://example.com/")),
  websocket: () => refused(() => WebSocket.connect("wss://example.com/")),
  net: () => refused(() => connect("example.com", 80)),
};
const wrong = () => Object.entries(CHECKS).filter(([, check]) => { try { return !check(); } catch { return true; } }).map(([name]) => name);
"#;
    let source = format!("{imports}const SEP = {:?};\n{}", std::path::MAIN_SEPARATOR_STR, panel("", "text(`${Object.keys(CHECKS).length} checked, wrong: [${wrong()}]`)"));
    let mut rig = Rig::new(&[], &in_slot("own", "work", &source));
    let shown = rig.tree("own");
    assert!(shown.contains("20 checked, wrong: []"), "{shown}");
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
        "return ui.Select.new",
        "return ui.SelectState.new",
        "return ui.Tooltip.new",
        "return ui.Button.new('a').tooltip('over everything')",
        "return div().id('a').tooltip('over everything')",
        "return globalThis.__apply(div().id('a').__id, 'tooltip', ['over everything'])",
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
        rig.mods(vec![a_mod("tidy", "h", &[("main.js", &source)])]);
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
    changed.code[0] = main("", "text('swapped')");
    rig.mods(vec![changed]);
    assert!(rig.pane("tidy", "main").contains("not the file that was approved"));

    rig.mods(vec![a_mod("tidy", "h2", &[("main.js", &source)])]);
    assert!(rig.pane("tidy", "main").contains("approved"));
    let before = rig.update(|shell, _, _| shell.pane("tidy", "main"));
    let mut refresh = a_mod("tidy", "h2", &[("main.js", &source)]);
    refresh.bundle.files[0].code.channel = deckhand_protocol::frame::Channel::new(17).unwrap();
    rig.mods(vec![refresh]);
    let same = |a: &Option<Pane>, b: &Option<Pane>| matches!((a, b), (Some(Pane::View(a)), Some(Pane::View(b))) if a == b);
    assert!(same(&before, &rig.update(|shell, _, _| shell.pane("tidy", "main"))), "the same version runs on");
    // Selection and reset change the pane set, not the approval or run.
    let mut inactive = a_mod("tidy", "h2", &[("main.js", &source)]);
    inactive.bundle.manifest.panes = Some(vec![]);
    rig.mods(vec![inactive]);
    assert_eq!(rig.pane("tidy", "main"), "none");
    rig.mods(vec![a_mod("tidy", "h2", &[("main.js", &source)])]);
    assert!(rig.pane("tidy", "main").contains("approved"));
    assert!(!same(&before, &rig.update(|shell, _, _| shell.pane("tidy", "main"))));
    // a version that is no longer approved stops, whatever the new one does
    rig.mods(vec![a_mod("tidy", "h3", &[("main.js", "syntax error here")])]);
    assert!(rig.pane("tidy", "main").starts_with("failed: "), "never the old bytes");
    rig.mods(vec![]);
    assert_eq!(rig.pane("tidy", "main"), "none");
    assert_eq!(rig.problems(), json!({}));
}

#[test]
fn a_mod_that_loops_throws_or_hoards_harms_only_itself() {
    let own = in_slot("own", "work", &panel("this.n = watch((s) => s.views.jobs?.unread);", "text(`own ${this.n.value}`).child(ui.Badge.new('x'))"));
    let slot = in_slot("slot", "work", &panel("", "ui.Panel.new().child(deckhand.ModSlot.new('a', { mod: 'bad', pane: 'main' })).child(deckhand.ModSlot.new('b', { mod: 'good', pane: 'main' }))"));
    let good = main("this.n = watch((s) => s.views.plugins?.good?.data.tick);", "text(`good ${this.n.value}`)");
    let unread = "this.n = watch((s) => s.views.plugins?.bad?.data.tick);";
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
        let started = time_budget::ran();
        rig.mods(vec![a_mod("bad", "h", &[("main.js", &bad)]), a_mod("good", "h", &[("main.js", &good)])]);
        rig.tick(2);
        time_budget::expect(&format!("a mod that {what}"), time_budget::ran() - started, std::time::Duration::from_secs(2), time_budget::REST);
        assert!(rig.pane("bad", "main").contains(why), "{what}: {}", rig.pane("bad", "main"));
        assert!(rig.problems()["mod:bad"].as_str().unwrap_or_default().contains(why), "{what}: {}", rig.problems());
        assert!(rig.pane("good", "main").contains("good 2"), "{what}: {}", rig.pane("good", "main"));
        assert!(rig.tree("own").contains("own 2"), "{what}: {}", rig.tree("own"));
    }
}

#[test]
fn a_mod_that_queues_work_without_end_leaves_the_window_its_time() {
    let endless = "const again = () => Promise.resolve().then(again); again();";
    let mut rig = Rig::new(
        &in_slot(
            "own",
            "work",
            &panel("this.n = watch((s) => s.views.jobs?.unread);", "ui.Panel.new().child(text(`own ${this.n.value}`)).child(deckhand.ModSlot.new('a', { mod: 'bad', pane: 'main' }))"),
        ),
        &[],
    );
    // straight to the shell: `run_until_parked` would wait for the end of what has none
    let started = time_budget::ran();
    let body = vec![a_mod("bad", "h", &[("main.js", &main(endless, "text('bad')"))])];
    let shell = rig.shell.clone();
    rig.cx.update_window(rig.window, |_, _, cx| shell.update(cx, |shell, cx| approved(shell, body, cx))).unwrap();
    rig.cx.update_window(rig.window, |_, _, cx| shell.update(cx, |shell, cx| shows(shell, json!({ "jobs": { "unread": 5 } }), cx))).unwrap();
    rig.cx.update_window(rig.window, |_, window, cx| window.draw(cx).clear(cx)).unwrap();
    time_budget::expect("a mod's work without end", time_budget::ran() - started, std::time::Duration::from_millis(500), time_budget::REST);
    let view = rig.cx.update(|cx| shell.read(cx).panel_view("own"));
    assert!(rig.described(view).contains("own 5"), "{endless}");
}

#[test]
fn a_mods_timers_without_end_leave_the_window_its_time() {
    let own = panel(
        "this.n = watch((s) => s.views.jobs?.unread);",
        "ui.Panel.new().child(text(`own ${this.n.value}`)).child(deckhand.ModSlot.new('a', { mod: 'bad', pane: 'main' })).child(deckhand.ModSlot.new('b', { mod: 'good', pane: 'main' }))",
    );
    let good = main("this.n = watch((s) => s.views.plugins?.good?.data.tick);", "text(`good ${this.n.value}`)");
    let show = "text(`ticks ${this.n}`)";
    for (init, hangs) in [
        ("this.n = 0; const again = (cx) => { this.n += 1; cx.notify(); cx.timer.after(0, again); }; cx.timer.after(0, again);", false),
        ("this.n = 0; cx.timer.every(0, (cx) => { this.n += 1; cx.notify(); });", false),
        ("this.n = 0; cx.timer.every(0, () => { while (true) {} });", true),
    ] {
        let mut rig = Rig::new(&in_slot("own", "work", &own), &[]);
        rig.mods(vec![a_mod("bad", "h", &[("main.js", &main(init, show))]), a_mod("good", "h", &[("main.js", &good)])]);
        assert!(rig.pane("bad", "main").contains("ticks 0"), "it starts: {init}: {}", rig.pane("bad", "main"));
        for rev in 1..=10 {
            rig.cx.advance_clock(std::time::Duration::from_millis(20));
            rig.tick(rev);
            assert!(rig.tree("own").contains(&format!("own {rev}")) && rig.pane("good", "main").contains(&format!("good {rev}")), "{init}: {}", rig.tree("own"));
        }
        let shown = rig.pane("bad", "main");
        if hangs {
            assert!(shown.contains("too long"), "{shown}");
        } else {
            let ticks: u32 = shown.split_once("ticks ").unwrap().1.chars().take_while(char::is_ascii_digit).collect::<String>().parse().unwrap();
            assert!((5..=13).contains(&ticks), "one a frame in 200 ms: {init}: {ticks}");
        }
        // with the mod its timers go
        rig.mods(vec![]);
        rig.cx.advance_clock(std::time::Duration::from_secs(1));
        rig.settle();
        assert_eq!(rig.pane("bad", "main"), "none");
    }
}

#[test]
fn an_overrun_is_one_strike() {
    // the loop takes the time of all jobs of its turn
    let jobs = "this.n = watch((s) => s.views.plugins?.tidy?.data.tick); this.done = 0; this.go = () => { Promise.resolve().then(() => { while (true) {} }); for (let i = 0; i < 3; i++) Promise.resolve().then(() => { for (let k = 0; k < 12000; k++); this.done += 1; }); };";
    let mut rig = with_pane(&main(jobs, "div().id('all').size_full().on_click(() => this.go()).child(text(`done ${this.done} at ${this.n.value}`))"));
    let strikes = |rig: &mut Rig| rig.update(|shell, _, _| shell.strikes("tidy"));
    assert_eq!(strikes(&mut rig), Some(0));
    rig.press(600., 400.);
    rig.tick(2);
    rig.tick(3);
    assert_eq!(strikes(&mut rig), Some(1), "{}", rig.problems());
    assert!(rig.pane("tidy", "main").contains("done 3 at 3"), "the others ran later: {}", rig.pane("tidy", "main"));

    // nor is what the handler that is stopped left to do another one
    let mut rig = with_pane(&main("", "div().id('all').size_full().on_click(() => { Promise.resolve().then(() => { while (true) {} }); while (true) {} }).child(text('fine'))"));
    rig.press(600., 400.);
    assert_eq!(strikes(&mut rig), Some(1), "{}", rig.problems());
}

#[test]
fn a_mistake_after_an_overrun_is_no_strike() {
    // what `init` left to do is stopped, the pane's own or that of a view in it; `render` only throws, later
    let kid = "class Kid extends View { init() { Promise.resolve().then(() => { while (true) {} }); } render() { return div(); } }";
    for looping in ["Promise.resolve().then(() => { while (true) {} });", "this.kid = cx.new(Kid);"] {
        let init = format!("{looping} this.n = watch((s) => s.views.plugins?.tidy?.data.tick);");
        let source = main(&init, "(() => { if (this.n.value > 0) throw new Error('on purpose'); return text('fine') })()");
        let mut rig = with_pane(&format!("{source}\n{kid}"));
        assert!(rig.pane("tidy", "main").contains("fine"), "{}", rig.pane("tidy", "main"));
        let strikes = |rig: &mut Rig| rig.update(|shell, _, _| shell.strikes("tidy"));
        assert_eq!(strikes(&mut rig), Some(1), "{looping} {}", rig.problems());
        for rev in 2..7 {
            rig.tick(rev);
        }
        assert!(rig.pane("tidy", "main").contains("on purpose"), "{}", rig.pane("tidy", "main"));
        assert_eq!(strikes(&mut rig), Some(1), "{looping}");
    }
}

#[test]
fn a_mod_that_hangs_again_and_again_is_stopped_for_good() {
    let source = main("this.n = watch((s) => s.views.plugins?.bad?.data.tick);", "(() => { while (this.n.value > 0) {} return text('calm') })()");
    let slot = in_slot("slot", "work", &panel("", "deckhand.ModSlot.new('a', { mod: 'bad', pane: 'main' })"));
    let mut rig = Rig::new(&slot, &[]);
    rig.full(json!({ "jobs": { "unread": 0 } }));
    rig.mods(vec![a_mod("bad", "h", &[("main.js", &source)])]);
    assert!(rig.pane("bad", "main").contains("calm"));
    for rev in 2..5 {
        rig.tick(rev);
    }
    assert!(rig.pane("bad", "main").contains("too long"), "{}", rig.pane("bad", "main"));
    let failures = |rig: &Rig| rig.events.borrow().iter().filter(|event| matches!(event, ShellEvent::ScriptFailed(failure) if failure.origin == Origin::Mod("bad".into()))).count();
    let before = failures(&rig);
    assert_eq!(before, 3);
    rig.tick(99);
    assert_eq!(failures(&rig), before, "it does not run any more");
    rig.mods(vec![a_mod("bad", "h2", &[("main.js", &main("", "text('mended')"))])]);
    assert!(rig.pane("bad", "main").contains("mended"));
}

#[test]
fn a_loop_is_a_strike_wherever_it_is() {
    for body in [
        "while (true) {}",
        "(async () => { while (true) {} })()",
        "cx.spawn(() => { while (true) {} })",
        "cx.spawn(async (cx) => { await cx.sleep(1); while (true) {} })",
        "cx.timer.after(1, () => { while (true) {} })",
    ] {
        let mut rig = with_pane(&main("", &format!("div().id('all').size_full().on_click((_, cx) => {{ {body}; }}).child(text('fine'))")));
        for strikes in 1..=2 {
            rig.press(600., 400.);
            rig.cx.advance_clock(std::time::Duration::from_millis(100));
            rig.settle();
            assert_eq!(rig.update(|shell, _, _| shell.strikes("tidy")), Some(strikes), "{body}: {}", rig.problems());
        }
    }
}

#[test]
fn a_plugin_refresh_verifies_all_files_even_when_the_run_did_not_change() {
    let mut rig = Rig::new(&[], &[]);
    let script = main("", "text('live')");
    let mut one = a_mod("tidy", "h", &[("main.js", &script), ("layout.json", "{}")]);
    one.bundle.manifest.layouts = Some(serde_json::from_value(json!([{"id":"compact","title":"Compact","file":"ui/layout.json"}])).unwrap());
    for i in [1, 0] {
        rig.mods(vec![one.clone()]);
        assert!(rig.pane("tidy", "main").contains("live"));
        let mut broken = one.clone();
        broken.code[i].replace_range(0..1, " ");
        rig.mods(vec![broken]);
        assert!(rig.pane("tidy", "main").contains("not the file that was approved"));
    }
}

#[test]
fn a_plugin_needs_the_live_grant_not_the_hash_on_the_card() {
    let mut rig = Rig::new(&[], &[]);
    let script = main("", "text('approved')");
    let one = a_mod("tidy", "approved", &[("main.js", &script)]);
    let mut pending = a_mod("tidy", "pending", &[("main.js", &script)]);
    rig.mods(vec![one.clone()]);
    let mut rows = rig.update(|shell, _, _| json!(shell.views().plugins));
    rows["tidy"]["about"]["package"] = json!(pending.bundle.package);
    rows["tidy"]["about"]["state"] = json!("waiting_for_review");
    rig.delta(2, json!({ "plugins": rows }));
    assert!(rig.pane("tidy", "main").contains("approved"));
    for which in ["waiting", "remote", "generation", "capabilities", "manifest", "panes"] {
        if which != "waiting" {
            pending = one.clone();
        }
        match which {
            "remote" => pending.bundle.local = false,
            "generation" => pending.bundle.generation = deckhand_protocol::number::Count::new(2).unwrap(),
            "capabilities" => pending.bundle.capabilities.clear(),
            "manifest" => pending.bundle.manifest.id = "other".parse().unwrap(),
            "panes" => pending.bundle.manifest.panes.as_mut().unwrap()[0].title = deckhand_protocol::text::Line::cleaned("changed"),
            _ => {}
        }
        rig.update(|shell, _, cx| shell.run_mods(vec![pending.clone()], cx));
        assert_eq!(rig.pane("tidy", "main"), "none", "{which}");
        rig.update(|shell, _, cx| shell.run_mods(vec![one.clone()], cx));
        assert!(rig.pane("tidy", "main").contains("approved"));
    }
    rows["tidy"]["about"]["generation"] = json!(2);
    rig.delta(3, json!({ "plugins": rows }));
    assert_eq!(rig.pane("tidy", "main"), "none");
}

#[test]
fn a_plugin_override_is_not_an_ordinary_pane() {
    let mut rig = Rig::new(&[], &[]);
    let script = main("", "text('not yet')");
    let mut one = a_mod("tidy", "h", &[("main.js", &script)]);
    one.bundle.capabilities.push(deckhand_protocol::plugin::PluginCapability::UiOverride);
    one.bundle.manifest.capabilities.clone_from(&one.bundle.capabilities);
    one.bundle.manifest.panel_overrides = Some(serde_json::from_value(json!([{"panel":"status_bar","pane":"main","title":"Status"}])).unwrap());
    rig.mods(vec![one]);
    assert_eq!(rig.pane("tidy", "main"), "none");
    assert_eq!(rig.problems(), json!({}));
}

#[test]
fn a_plugin_theme_is_registered_by_the_host_but_cannot_select_itself() {
    use deckhand_kit::{KitThemeExt as _, ThemeRegistry};
    use deckhand_protocol::{settings::PluginLook, text::Line};
    let file = include_str!("../../../../defaults/themes/deckhand.json");
    let personal = file.replace("\"Deckhand\"", "\"Personal\"");
    let mut rig = Rig::new(&[], &[("themes/deckhand.json".into(), personal)]);
    let package = |text| {
        let mut one = a_mod("tidy", "h", &[("paint.json", text)]);
        one.bundle.manifest.panes = None;
        one.bundle.manifest.themes = Some(serde_json::from_value(json!([{"id":"sea","title":"Sea","file":"ui/paint.json"}])).unwrap());
        one
    };
    let one = package(file);
    let look = PluginLook { plugin: one.bundle.plugin.clone(), package: one.bundle.package, id: Line::cleaned("sea") };
    let registered = |rig: &mut Rig| rig.update(|shell, _, _| shell.plugin_theme(&look).map(|t| t.name.to_string()));
    rig.full(json!({ "settings": super::look("plugin:tidy/sea", "light") }));
    let mut incomplete = one.clone();
    incomplete.bundle.manifest.panes = a_mod("tidy", "h", &[]).bundle.manifest.panes;
    rig.mods(vec![incomplete]);
    assert!(registered(&mut rig).is_none(), "no theme from a package missing a pane's code");
    rig.mods(vec![one.clone()]);
    assert_eq!(registered(&mut rig).as_deref(), Some("plugin:tidy/sea"));
    rig.update(|shell, _, cx| {
        assert_eq!(cx.global::<ThemeRegistry>().get("deckhand").unwrap().label.as_ref(), "Personal");
        assert!(Arc::ptr_eq(&cx.kit().theme, ThemeRegistry::shipped("deckhand").unwrap()));
        let wrong = PluginLook { package: a_mod("tidy", "other", &[]).bundle.package, ..look.clone() };
        assert!(shell.plugin_theme(&wrong).is_none());
    });
    let mut settings = super::look("warm", "light");
    settings["ui_look"] = json!({"theme":{"kind":"plugin","plugin":"tidy","package":look.package,"id":"sea"},"layout":{"kind":"auto"},"panels":{},"reset_epoch":1});
    rig.delta(2, json!({"settings": settings}));
    let active = |rig: &mut Rig| rig.update(|_, _, cx| cx.kit().theme.name.to_string());
    assert_eq!(active(&mut rig), "plugin:tidy/sea");
    for bad in [
        package("{"),
        {
            let mut broken = one.clone();
            broken.code[0].push(' ');
            broken
        },
        {
            let mut missing = one.clone();
            missing.bundle.files.clear();
            missing.code.clear();
            missing
        },
    ] {
        rig.mods(vec![bad]);
        assert!(registered(&mut rig).is_none() && rig.problems()["mod:tidy"].is_string());
        assert_eq!(active(&mut rig), "warm");
        rig.mods(vec![one.clone()]);
        assert!(registered(&mut rig).is_some());
    }
    rig.update(|shell, _, cx| shell.forget_mods(Some(look.plugin.clone()), cx));
    assert!(registered(&mut rig).is_none());
    rig.mods(vec![one]);
    rig.delta(3, json!({"settings": {"plugins_paused": true}}));
    assert!(registered(&mut rig).is_none());
}

#[test]
fn a_plugin_layout_cannot_write_the_job_draft() {
    let shipped = ["sidebar", "work", "ide", "overlays"].map(|name| in_slot(name, name, &panel("", "div().hidden()"))).concat();
    let mut rig = Rig::new(&shipped, &[]);
    rig.update(Shell::integrate_titlebar);
    let integrated = |rig: &mut Rig| rig.update(|shell, _, _| shell.ui("traffic_lights").is_some());
    assert!(integrated(&mut rig));
    let mut one = a_mod("tidy", "h", &[("layout.json", r#"{"name":"tiny","root":{"row":[{"slot":"ide","size":{"from":"ui.job_form","min":200,"max":400,"default":300}}]}}"#)]);
    one.bundle.manifest.panes = None;
    one.bundle.manifest.layouts = Some(serde_json::from_value(json!([{"id":"compact","title":"Compact","file":"ui/layout.json"}])).unwrap());
    let look = deckhand_protocol::settings::PluginLook { plugin: one.bundle.plugin.clone(), package: one.bundle.package, id: deckhand_protocol::text::Line::cleaned("compact") };
    let mut valid = a_mod("tidy", "h", &[("layout.json", r#"{"name":"tiny","root":{"slot":"status_bar"}}"#)]);
    valid.bundle.manifest = one.bundle.manifest.clone();
    let found = |rig: &mut Rig| rig.update(|shell, _, _| shell.plugin_layout(&look).is_some());
    rig.mods(vec![valid.clone()]);
    assert!(found(&mut rig));
    assert_eq!(rig.update(|shell, _, _| shell.state()["layout"].clone()), "main", "registration isn't activation");
    rig.delta(1, json!({"settings":{"ui_look":{"theme":{"kind":"shipped"},"layout":{"kind":"plugin","plugin":"tidy","package":look.package,"id":"compact"},"panels":{},"reset_epoch":1}}}));
    assert_eq!(rig.update(|shell, _, _| shell.state()["layout"].clone()), "tiny");
    assert!(!integrated(&mut rig), "the plugin layout needs a separate title strip");
    rig.mods(vec![one]);
    assert!(integrated(&mut rig), "falling back restores the integrated title");
    assert_eq!(rig.update(|shell, _, _| shell.state()["layout"].clone()), "main");
    assert!(!found(&mut rig));
    assert!(rig.problems()["mod:tidy"].as_str().unwrap_or_default().contains("ui.job_form"));
    rig.update(Shell::reset_to_shipped);
    rig.mods(vec![valid]);
    assert!(!found(&mut rig));
}
