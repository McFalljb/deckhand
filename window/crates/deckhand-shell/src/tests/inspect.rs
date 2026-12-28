//! What Inspect UI gets to point at ([`InspectRecorder`]).

use gpui_kit::{Pixels, Point, point};

use super::{components::drawn, *};

impl Rig {
    fn inspect(&mut self, on: bool) {
        self.cx.update_window(self.window, |_, window, cx| InspectRecorder::set_active(on, window, cx)).unwrap();
        self.settle();
    }

    fn nodes(&mut self) -> Vec<InspectedNode> {
        self.cx.update(|cx| cx.try_global::<InspectRecorder>().map(InspectRecorder::nodes).unwrap_or_default())
    }

    fn node(&mut self, path: &str) -> InspectedNode {
        let all = self.nodes();
        all.iter().find(|node| node.path == path).unwrap_or_else(|| panic!("no {path} in {:#?}", all.iter().map(|node| &node.path).collect::<Vec<_>>())).clone()
    }

    /// The paths of what is hit: by its place alone, and as the pointer has it.
    fn hits(&mut self, at: Point<Pixels>) -> [String; 2] {
        let window = self.window;
        self.cx
            .update_window(window, |_, window, cx| {
                let recorder = cx.global::<InspectRecorder>();
                [recorder.hit(at), recorder.hit_in(at, window)].map(|node| node.map_or(String::new(), |node| node.path))
            })
            .unwrap()
    }
}

const PAGE: &str = r#"ui.Panel.new().child(
  ui.Stack.new().w(300).child(ui.Button.new("go").label("Run it").variant("primary").disabled(true)).child(ui.Row.new().w(200).h(40).on_click(() => {}).child(ui.Stack.new().size_full()))
)"#;

#[test]
fn nothing_is_noted_until_somebody_inspects_and_then_all_of_each_frame() {
    let page = panel("this.n = watch((s) => s.views.jobs?.unread ?? 0);", PAGE);
    let bar = panel("this.n = watch((s) => s.views.jobs?.unread ?? 0);", "ui.Text.new(`unread ${this.n.value}`)");
    let mut rig = Rig::new(&in_slot("page", "work", &page), &in_slot("bar", "status_bar", &bar));
    rig.full(json!({ "jobs": { "unread": 0 } }));
    assert_eq!(rig.problems(), json!({}));
    assert!(rig.nodes().is_empty());

    rig.inspect(true);
    let nodes = rig.nodes();
    let paths: Vec<&str> = nodes.iter().map(|node| node.path.as_str()).collect();
    assert_eq!(paths, ["root", "panel", "panel/stack", "panel/stack/go", "panel/stack/row", "panel/stack/row/stack", "text"], "as they are painted");
    let go = rig.node("panel/stack/go");
    assert_eq!((go.component.as_ref(), go.provider.as_ref(), go.file.as_ref()), ("deckhand.page", "bundled:deckhand", "panels/page/main.js"));
    assert_eq!((go.role.as_ref(), go.label.as_ref(), go.visible.as_ref(), go.props.as_str(), go.is_container), ("button", "Run it", "Run it", "disabled=true selected=false variant=primary", false));
    let (page, list, row) = (rig.node("panel"), rig.node("panel/stack"), rig.node("panel/stack/row"));
    assert!(page.is_container && page.bounds.size.width == px(1200.) && list.bounds.size.width == px(300.) && row.bounds.size == size(px(200.), px(40.)), "{page:?} {list:?} {row:?}");
    assert!(go.bounds.top() == list.bounds.top() && row.bounds.top() == go.bounds.bottom());
    let unread = rig.node("text");
    assert_eq!((unread.provider.as_ref(), unread.visible.as_ref()), ("user:bar", "unread 0"));

    assert_eq!(rig.hits(go.bounds.center()), ["panel/stack/go"; 2]);
    assert_eq!(rig.hits(row.bounds.center()), ["panel/stack/row"; 2], "not what only fills it");
    assert_eq!(rig.hits(list.bounds.origin + point(px(250.), row.bounds.bottom() - list.bounds.top() - px(1.))), ["panel/stack"; 2]);
    assert_eq!(rig.hits(point(px(600.), px(300.))), ["panel"; 2]);
    assert_eq!(rig.hits(point(px(-5.), px(300.))), [""; 2]);

    // one panel changes: each is there once still
    rig.delta(2, json!({ "jobs": { "unread": 3 } }));
    assert_eq!(rig.nodes().len(), nodes.len());
    assert_eq!(rig.node("text").visible.as_ref(), "unread 3");

    rig.inspect(false);
    assert!(rig.nodes().is_empty());
    rig.delta(3, json!({ "jobs": { "unread": 4 } }));
    assert!(rig.nodes().is_empty());
    rig.inspect(true);
    assert_eq!(rig.node("text").visible.as_ref(), "unread 4");
}

// Inspecting moves nothing: a panel that is laid out by itself is so still.
#[test]
fn the_picture_is_the_same_while_inspecting() {
    let mut rig = drawn(&panel("", &format!("div().flex().gap(4).child({PAGE}).child(ui.Card.new().child(ui.Text.new('Card')))")));
    let before = rig.pixels();
    rig.inspect(true);
    assert!(rig.nodes().len() > 5);
    assert!(before == rig.pixels());
}

#[test]
fn a_dialog_is_over_what_is_behind_it() {
    let init = "this.modal = ui.OverlayState.new('modal'); this.confirm = ui.OverlayState.new('modal'); this.name = ui.InputState.new('Name', 'secret');";
    let body = r#"ui.Panel.new().child(ui.Button.new("form").label("Form").w_full().h(100).on_click((_, cx) => { this.modal.open(); cx.notify(); }))
        .child(ui.Button.new("ask").label("Ask").w_full().h(100).on_click((_, cx) => { this.confirm.open(); cx.notify(); }))
        .child(ui.FormModal.new(this.modal, "New job").child(ui.Input.new(this.name).label("Name")))
        .child(ui.ConfirmModal.new(this.confirm, "Delete it?", "It cannot be undone."))"#;
    let mut rig = Rig::new(&in_slot("page", "work", &panel(init, body)), &[]);
    rig.inspect(true);
    let form = rig.node("panel/form").bounds;
    rig.press(20., f32::from(form.top()) + 10.);
    let field = rig.nodes().into_iter().find(|node| node.role == "input").expect("the form is open");
    assert_eq!((field.path.as_str(), field.component.as_ref()), ("panel/form_modal/input", "deckhand.page"), "drawn last, and still the panel's");
    assert_eq!(rig.hits(field.bounds.center()), ["panel/form_modal/input"; 2]);
    assert_eq!(rig.hits(form.center()), ["panel/form_modal"; 2], "its scrim, not the button behind it");
    rig.key("escape");
    assert_eq!(rig.hits(form.center())[1], "panel/form", "it closed");

    let ask = rig.node("panel/ask").bounds;
    rig.press(20., f32::from(ask.top()) + 10.);
    assert_eq!(rig.hits(ask.center()), ["panel/confirm_modal"; 2], "the kit draws all of it");
    assert_eq!(rig.node("panel/confirm_modal").label.as_ref(), "Delete it?");
}

#[test]
fn the_list_of_a_dropdown_is_the_dropdown() {
    let init = "this.pick = ui.SelectState.new(['a', 'b'], ['First', 'Second'], 'a');";
    let body = "ui.Panel.new().child(ui.Select.new(this.pick).label('Pick').w(200)).child(ui.Row.new().h(400).on_click(() => {}))";
    let mut rig = Rig::new(&in_slot("page", "work", &panel(init, body)), &[]);
    rig.inspect(true);
    let pick = rig.node("panel/select");
    assert_eq!((pick.label.as_ref(), pick.visible.as_ref()), ("Pick", ""));
    let below = pick.bounds.bottom_left() + point(px(30.), px(25.));
    assert_eq!(rig.hits(below)[1], "panel/row");
    let at = pick.bounds.center();
    rig.press(at.x.into(), at.y.into());
    rig.settle();
    assert_eq!(rig.hits(below)[1], "panel/select");
}

// The dialog's ground is the whole window: the list is over it, and over what is in the dialog.
#[test]
fn the_list_of_a_dropdown_in_a_dialog_is_the_dropdown() {
    let init = "this.modal = ui.OverlayState.new('modal'); this.behind = ui.SelectState.new(['a'], ['First'], 'a'); this.pick = ui.SelectState.new(['a', 'b', 'c', 'd'], ['First', 'Second', 'Third', 'Fourth'], 'a'); this.name = ui.InputState.new('Name');";
    let body = r#"ui.Panel.new().child(ui.Button.new("form").label("Form").w_full().h(100).on_click((_, cx) => { this.modal.open(); cx.notify(); })).child(ui.Select.new(this.behind).w(200))
        .child(ui.FormModal.new(this.modal, "New job").child(ui.Select.new(this.pick).label("Pick")).child(ui.Input.new(this.name).label("Name")))"#;
    let mut rig = Rig::new(&in_slot("page", "work", &panel(init, body)), &[]);
    rig.inspect(true);
    let form = rig.node("panel/form").bounds;
    rig.press(20., f32::from(form.top()) + 10.);
    let (pick, name) = (rig.node("panel/form_modal/select").bounds, rig.node("panel/form_modal/input").bounds);
    // on the field under it, between the two, and lower than all of the dialog
    let on = [name.center(), pick.bottom_left() + point(px(30.), px(9.)), point(pick.center().x, pick.bottom() + px(110.))];
    assert_eq!(on.map(|at| rig.hits(at)[1].clone()), ["panel/form_modal/input", "panel/form_modal", "panel/form_modal"], "it is shut");
    let at = pick.center();
    rig.press(at.x.into(), at.y.into());
    rig.settle();
    assert_eq!(on.map(|at| rig.hits(at)[1].clone()), ["panel/form_modal/select"; 3]);
    assert_eq!(rig.hits(form.origin + point(px(20.), px(10.)))[1], "panel/form_modal", "beside the list it is still the dialog");
}

fn tab(id: u32, kind: &str, title: &str) -> Value {
    let shows = match kind {
        "browser" => json!({ "kind": kind, "url": "", "loading": false, "page": "unloaded", "private_page": false, "per_cent_zoom": 100 }),
        _ => json!({ "kind": kind, "state": "at_prompt" }),
    };
    json!({ "tab": format!("tab_{id}"), "session": "ses_1", "title": title, "mark": "quiet", "unseen": false, "placement": "host", "preview": false, "pinned": false, "shows": shows })
}

// What is typed and what a tab shows is the user's.
#[test]
fn what_fields_and_surfaces_hold_is_not_noted() {
    let init = "this.name = ui.InputState.new('Name', 'hunter2'); this.find = ui.InputState.new('Find', 'hunter2'); this.notes = ui.TextAreaState.new('Notes', 'hunter2'); this.edit = ui.InlineEditState.new('Title', 'hunter2');";
    let kinds: String = SurfaceKind::NAMED.iter().map(|(kind, _)| format!(".child(deckhand.Surface.new('s-{kind}', {{ kind: '{kind}', tab: 'tab_7', text: 'hunter2' }}))")).collect();
    let body = format!(
        "ui.Panel.new().child(ui.Input.new(this.name).label('Name')).child(ui.SearchInput.new(this.find)).child(ui.TextArea.new(this.notes)).child(ui.InlineEditRow.new(this.edit)).child(div().h(200){kinds})"
    );
    let mut rig = Rig::new(&in_slot("page", "work", &panel(init, &body)), &[]);
    rig.full(json!({ "tabs": { "tab_7": tab(7, "shell", "notes.md") }, "desk": { "tab": "tab_7" } }));
    rig.inspect(true);
    let nodes = rig.nodes();
    assert!(!format!("{nodes:?}").contains("hunter2"));
    for role in ["input", "search_input", "text_area", "inline_edit_row"].into_iter().chain(["terminal"]) {
        let node = nodes.iter().find(|node| node.role == role).unwrap_or_else(|| panic!("no {role}"));
        assert_eq!(node.visible.as_ref(), "", "{role}");
    }
    let terminal = rig.node("panel/s-terminal");
    assert_eq!((terminal.label.as_ref(), terminal.props.as_str()), ("tab_7 notes.md", ""));
}

// A page says its own title, and one that says none is called by its address.
#[test]
fn what_a_browser_tab_is_called_is_not_noted() {
    let strip = "watch((s) => s.views.tabs)";
    let one = "ui.Row.new().id(`tab-${t.tab}`).label(`${t.title}, in front`).on_click(() => {}).child(ui.Text.new(t.title)).child(ui.IconButton.new(`close-${t.tab}`, 'close', `Close ${t.title}`))";
    let body = format!(
        "ui.Panel.new().child(ui.Button.new('nav-settings').label('Settings')).children(Object.values(this.tabs.value ?? {{}}).map((t) => {one})).child(div().h(200).child(deckhand.Surface.new('page', {{ kind: 'browser', tab: 'tab_7' }})))"
    );
    let mut rig = Rig::new(&in_slot("page", "work", &panel(&format!("this.tabs = {strip};"), &body)), &[]);
    let (host, address) = ("Settings", "site.example/reset?token=secret");
    let tabs =
        |kind: &str| json!({ "tab_6": tab(6, kind, host), "tab_7": tab(7, kind, address), "tab_8": tab(8, kind, "New tab"), "tab_9": tab(9, "shell", "notes.md"), "tab_10": tab(10, kind, host) });
    rig.full(json!({ "tabs": tabs("browser"), "desk": { "tab": "tab_7" } }));
    rig.inspect(true);
    assert_eq!(rig.problems(), json!({}));
    let nodes = rig.nodes();
    assert!(!["site.example", "token", "secret"].iter().any(|word| format!("{nodes:?}").contains(word)), "{nodes:#?}");
    // unrelated UI labels with the same text as a browser tab title are never rewritten
    assert_eq!(rig.node("panel/nav-settings").label.as_ref(), "Settings");
    let page = rig.node("panel/page");
    assert_eq!((page.role.as_ref(), page.label.as_ref(), page.visible.as_ref()), ("browser", "tab_7", ""));
    // each browser tab uses its own id even when two pages share the same title
    assert_eq!(rig.node("panel/tab-tab_6").label.as_ref(), "tab_6, in front");
    assert_eq!(rig.node("panel/tab-tab_6/text").visible.as_ref(), "tab_6");
    assert_eq!(rig.node("panel/tab-tab_6/close-tab_6").label.as_ref(), "Close tab_6");
    assert_eq!(rig.node("panel/tab-tab_7").label.as_ref(), "tab_7, in front");
    assert_eq!(rig.node("panel/tab-tab_7/text").visible.as_ref(), "tab_7");
    assert_eq!(rig.node("panel/tab-tab_7/close-tab_7").label.as_ref(), "Close tab_7");
    assert_eq!(rig.node("panel/tab-tab_10").label.as_ref(), "tab_10, in front");
    assert_eq!(rig.node("panel/tab-tab_10/close-tab_10").label.as_ref(), "Close tab_10");
    assert_eq!((rig.node("panel/tab-tab_8/close-tab_8").label.as_ref(), rig.node("panel/tab-tab_9/close-tab_9").label.as_ref()), ("Close New tab", "Close notes.md"), "neither is a page's own word");

    // whatever kind the tab is said to be, the surface is a page
    rig.delta(2, json!({ "tabs": tabs("shell") }));
    assert_eq!(rig.node("panel/page").label.as_ref(), "tab_7");
}

#[test]
fn a_mods_pane_is_the_mods() {
    let mut rig = Rig::new(&in_slot("work", "work", &panel("", "ui.Panel.new().child(deckhand.ModSlot.new('slot', { mod: 'tidy', pane: 'main' }))")), &[]);
    rig.mods(vec![a_mod("tidy", "h1", &[("main.js", &panel("", "ui.Text.new('Tidy')"))])]);
    rig.inspect(true);
    let title = rig.nodes().into_iter().find(|node| node.visible == "Tidy").expect("its pane is drawn");
    assert_eq!((title.component.as_ref(), title.provider.as_ref(), title.file.as_ref()), ("mod.tidy", "mod:tidy", "mods/tidy/ui/main.js"));
}

#[test]
fn the_generation_counts_the_reloads_that_took() {
    let mut rig = Rig::new(&[], &in_slot("mine", "work", &panel("", "text('one')")));
    let generation = |rig: &mut Rig| rig.update(|shell, _, _| shell.ui_generation());
    let first = generation(&mut rig);
    rig.update(Shell::reload);
    assert_eq!(generation(&mut rig), first, "nothing changed");
    rig.edit(&[("panels/mine/main.js", &panel("", "text('two')"))]);
    assert_eq!(generation(&mut rig), first + 1);
    rig.edit(&[("panels/mine/main.js", "export default class {")]);
    assert_eq!(generation(&mut rig), first + 1, "it does not load, and the last one stays");
    rig.edit(&[("layouts/main.json", r#"{"name":"main","root":{"slot":"work"}}"#)]);
    assert_eq!(generation(&mut rig), first + 2);
    let theme = fs::read_to_string(format!("{DEFAULTS}/themes/ghostty.json")).unwrap().replacen("\"ghostty\"", "\"mine\"", 1);
    rig.edit(&[("themes/mine.json", &theme)]);
    assert_eq!(generation(&mut rig), first + 3);
    rig.mods(vec![a_mod("tidy", "h1", &[("main.js", &panel("", "text('tidy')"))])]);
    assert_eq!(generation(&mut rig), first + 4);
}

#[test]
fn management_is_drawn_once_above_a_layout_without_work_or_layers() {
    let mut defaults = Vec::new();
    for (name, slot) in [("plugins", "work"), ("services", "work"), ("atlas", "work"), ("settings", "overlays"), ("overlays", "overlays"), ("kit_gallery", "kit_gallery"), ("update_bar", "update_bar")]
    {
        defaults.extend(in_slot(name, slot, &panel("", &format!("ui.Text.new('{name}')"))));
    }
    let mut rig = Rig::new(&defaults, &[("layouts/main.json".into(), r#"{"name":"tiny","root":{"slot":"status_bar"}}"#.into())]);
    rig.inspect(true);
    for open in [false, true, false] {
        rig.update(|shell, _, cx| shell.set_ui(Map::from_iter([("kit_gallery".into(), open.into())]), cx));
        assert_eq!(rig.update(|shell, _, _| shell.slot_covers("kit_gallery")), open);
        for name in ["plugins", "settings", "overlays", "services", "atlas", "update_bar", "kit_gallery"] {
            let count = rig.nodes().iter().filter(|n| n.visible == name && n.provider == "bundled:deckhand").count();
            assert_eq!(count, usize::from(name != "kit_gallery" || open), "{name}");
        }
    }
}

fn status(id: &str, source: &str) -> ModCode {
    let mut one = a_mod(id, "v1", &[("main.js", source), ("status/main.js", source)]);
    one.bundle.capabilities.push(deckhand_protocol::plugin::PluginCapability::UiOverride);
    one.bundle.manifest.capabilities.clone_from(&one.bundle.capabilities);
    one.bundle.manifest.panel_overrides = Some(serde_json::from_value(json!([{"panel":"status_bar","pane":"bar","title":"Status"}])).unwrap());
    let panes = one.bundle.manifest.panes.as_mut().unwrap();
    panes.push(serde_json::from_value(json!({"id":"bar","kind":"panel","title":"Status","entry":"ui/status/main.js"})).unwrap());
    one
}

fn use_status(one: &ModCode) -> Value {
    json!({"settings":{"ui_look":{"theme":{"kind":"shipped"},"layout":{"kind":"auto"},"panels":{"status_bar":{"kind":"plugin","plugin":one.bundle.plugin,"package":one.bundle.package,"pane":"bar"}},"reset_epoch":3}}})
}

#[test]
fn status_placement_changes_neither_authority_nor_provenance() {
    let source =
        panel("this.all = watch(s => s.views);", "ui.Button.new('go').label(JSON.stringify([this.all.value, typeof deckhand.Surface, typeof deckhand.ModSlot])).on_click(() => action('refresh'))");
    let one = status("tidy", &source);
    let mut offered = one.clone();
    offered.bundle.manifest.panes.as_mut().unwrap().pop();
    let slot = panel("", "deckhand.ModSlot.new('slot', {mod:'tidy',pane:'main'})");
    let mut rig = Rig::new(&[in_slot("work", "work", &slot), in_slot("status_bar", "status_bar", &panel("", "ui.Text.new('shipped')"))].concat(), &[]);
    rig.inspect(true);
    rig.mods(vec![offered]);
    let ordinary = |rig: &mut Rig| {
        rig.update(|shell, _, _| match shell.pane("tidy", "main") {
            Some(Pane::View(view)) => view.entity_id(),
            _ => panic!("ordinary pane"),
        })
    };
    let before = ordinary(&mut rig);
    rig.delta(1, use_status(&one));
    assert_eq!(rig.pane("tidy", "bar"), "none", "selection alone is not code");
    assert!(rig.host.mounted.borrow().iter().all(|s| matches!(&s.kind,SurfaceKind::ModSlot {mod_id,pane_id} if mod_id=="tidy" && pane_id=="main")));
    rig.host.mounted.borrow_mut().clear(); // the ordinary slot had no package on first draw
    rig.mods(vec![one.clone()]);
    assert_eq!(ordinary(&mut rig), before, "placing the bar must not reload the ordinary pane");
    let buttons = |rig: &mut Rig| rig.nodes().into_iter().filter(|n| n.role == "button" && n.provider == "mod:tidy").collect::<Vec<_>>();
    let both = buttons(&mut rig);
    assert_eq!(both.len(), 2, "{:?}", rig.problems());
    assert_eq!(both.iter().map(|n| n.file.as_ref()).collect::<Vec<_>>(), ["mods/tidy/ui/main.js", "mods/tidy/ui/status/main.js"]);
    assert!(!rig.nodes().iter().any(|n| n.visible == "shipped"));
    for node in both {
        assert_eq!(serde_json::from_str::<Value>(&node.label).unwrap(), json!([{"plugins":{"tidy":{"data":{"tick":0,"own":"store-tidy"}}}},"undefined","undefined"]));
        let at = node.bounds.center();
        rig.press(f32::from(at.x), f32::from(at.y));
    }
    let call = json!({"type":"plugin.action","plugin":"tidy","package":one.bundle.package,"generation":1,"action":"refresh"});
    assert_eq!(rig.sent(), [call.clone(), call]);
    assert!(rig.host.mounted.borrow().is_empty());
    let mut stale = one.clone();
    stale.bundle.generation = 2.into();
    rig.update(|s, _, cx| s.run_mods(vec![stale], cx));
    assert!(buttons(&mut rig).is_empty(), "the old grant cannot start a new generation");
    rig.mods(vec![one.clone()]);
    assert_eq!(buttons(&mut rig).len(), 2);
    rig.update(Shell::reset_to_shipped);
    assert_eq!(buttons(&mut rig).len(), 1);
    rig.mods(vec![one.clone()]);
    assert_eq!(buttons(&mut rig).len(), 1);
    rig.mods(vec![]);
    assert!(buttons(&mut rig).is_empty());
}

#[test]
fn next_up_example_shares_one_entry_and_store_until_the_shipped_bar_returns() {
    let source = include_str!("../../../../../examples/plugins/next-up/ui/main.js");
    crate::shell::check_theme("signal", include_str!("../../../../../examples/plugins/next-up/ui/signal.json")).unwrap();
    crate::layout::Layout::plugin(include_str!("../../../../../examples/plugins/next-up/ui/focus.json")).unwrap();
    let mut one = a_mod("next-up", "1", &[("main.js", source)]);
    one.bundle.capabilities.extend([deckhand_protocol::plugin::PluginCapability::Focus, deckhand_protocol::plugin::PluginCapability::UiOverride]);
    let spec = &mut one.bundle.manifest;
    spec.capabilities.clone_from(&one.bundle.capabilities);
    spec.panel_overrides = Some(serde_json::from_value(json!([{"panel":"status_bar","pane":"bar","title":"Next Up"}])).unwrap());
    let slot = panel("", "deckhand.ModSlot.new('slot', {mod:'next-up',pane:'main'})");
    let mut rig = Rig::new(&[in_slot("work", "work", &slot), in_slot("status_bar", "status_bar", &panel("", "ui.Text.new('shipped')"))].concat(), &[]);
    rig.inspect(true);
    rig.mods(vec![one.clone()]);
    let shipped = |rig: &mut Rig| rig.nodes().iter().any(|n| n.visible == "shipped");
    assert!(shipped(&mut rig));
    let panes = one.bundle.manifest.panes.as_mut().unwrap();
    panes.push(serde_json::from_value(json!({"id":"bar","kind":"panel","title":"Next Up bar","entry":"ui/main.js"})).unwrap());
    rig.delta(1, use_status(&one));
    rig.mods(vec![one.clone()]);
    assert!(!shipped(&mut rig), "{:?}", rig.problems());
    let mut rows = rig.update(|shell, _, _| json!(shell.views().plugins));
    rows["next-up"]["data"]["last"] = json!("Focused");
    rig.delta(2, json!({"plugins":rows}));
    let nodes = rig.nodes();
    assert_eq!(nodes.iter().filter(|n| n.visible == "Last: Focused").count(), 2);
    for button in nodes.iter().filter(|n| n.label == "Next needing you") {
        let at = button.bounds.center();
        rig.press(f32::from(at.x), f32::from(at.y));
    }
    let call = json!({"type":"plugin.action","plugin":"next-up","package":one.bundle.package,"generation":1,"action":"next"});
    assert_eq!(rig.sent(), [call.clone(), call]);
    rig.mods(vec![]);
    assert!(shipped(&mut rig));
}

#[test]
fn status_strikes_follow_the_exact_root_and_successful_rebuilds_only() {
    let source = panel(
        "this.bar = props.pane === 'bar'; this.n = watch(s => s.views.plugins.tidy.data.tick);",
        "(() => { if (this.bar && this.n.value && this.n.value !== 3) throw Error('broken'); return ui.Text.new(this.bar ? 'placed' : 'ordinary') })()",
    );
    let one = status("tidy", &source);
    let mut rig = Rig::new(
        &[in_slot("work", "work", &panel("", "deckhand.ModSlot.new('slot', {mod:'tidy',pane:'main'})")), in_slot("status_bar", "status_bar", &panel("", "ui.Text.new('shipped')"))].concat(),
        &in_slot("status_bar", "status_bar", &panel("", "ui.Text.new('personal')")),
    );
    rig.inspect(true);
    rig.delta(1, use_status(&one));
    rig.mods(vec![one.clone()]);
    assert!(rig.nodes().iter().any(|n| n.visible == "placed"));
    for rev in 1..=6 {
        rig.tick(rev);
    }
    assert!(rig.nodes().iter().any(|n| n.visible == "shipped" && n.file == "panels/status_bar/main.js" && n.provider == "bundled:deckhand"));
    assert!(rig.nodes().iter().any(|n| n.visible == "ordinary"));
    assert!(!rig.nodes().iter().any(|n| n.visible == "personal"));
    let reports = rig.events.borrow().iter().filter_map(|e| if let ShellEvent::PanelReport(r) = e { Some(json!(r)) } else { None }).collect::<Vec<_>>();
    assert_eq!(reports.iter().map(|r| r["ended"]["how"].as_str().unwrap()).collect::<Vec<_>>(), ["failed", "failed", "well", "failed", "failed", "failed"]);
    for r in reports {
        assert_eq!(r["panel"], json!({"plugin":"tidy","package":one.bundle.package,"generation":1,"pane":"bar"}));
    }
    let mut renewed = one.clone();
    renewed.bundle.generation = 2.into();
    rig.mods(vec![renewed.clone()]);
    assert!(rig.nodes().iter().any(|n| n.visible == "placed"));
    renewed.code[0].push(' ');
    rig.mods(vec![renewed]);
    assert!(!rig.nodes().iter().any(|n| n.visible == "placed"));
    assert!(rig.nodes().iter().any(|n| n.visible == "shipped"), "a bad digest falls back to the same immutable presentation as a load failure");
}

#[test]
fn a_status_load_failure_falls_back_only_for_that_slot_and_is_reported_once() {
    let source = panel("if (props.pane === 'bar') throw new Error('bad mount');", "text('ordinary')");
    let one = status("tidy", &source);
    let mut rig = Rig::new(&in_slot("status_bar", "status_bar", &panel("", "ui.Text.new('shipped')")), &in_slot("status_bar", "status_bar", &panel("", "ui.Text.new('personal')")));
    rig.inspect(true);
    rig.mods(vec![one.clone()]);
    assert!(rig.nodes().iter().any(|n| n.visible == "personal"));
    rig.delta(1, use_status(&one));
    assert_eq!(rig.pane("tidy", "bar"), "none", "a descriptor sent before selection must not be cached as an activation");
    rig.mods(vec![one.clone()]);
    assert!(rig.nodes().iter().any(|n| n.visible == "shipped"));
    assert!(rig.pane("tidy", "main").contains("ordinary"));
    assert!(rig.problems()["mod:tidy"].as_str().unwrap().contains("bad mount"));
    rig.mods(vec![one.clone()]);
    let failures = rig.events.borrow().iter().filter_map(|event| if let ShellEvent::PanelReport(r) = event { Some(json!(r)) } else { None }).collect::<Vec<_>>();
    assert_eq!(failures.len(), 1);
    assert_eq!(failures[0]["panel"], json!({"plugin":"tidy","package":one.bundle.package,"generation":1,"pane":"bar"}));
    assert_eq!(failures[0]["ended"]["during"], "panel");
    let mut look = use_status(&one);
    for (source, expected) in [("user", "personal"), ("shipped", "shipped")] {
        look["settings"]["ui_look"]["panels"]["status_bar"] = json!({"kind":source});
        rig.delta(2, look.clone());
        assert!(rig.nodes().iter().any(|n| n.visible == expected));
    }
}
