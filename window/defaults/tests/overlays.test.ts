// The overlays: the palette, the launcher, Go to file, the welcome. (What draws them: ide.ts.)
import { afterAll, beforeAll, beforeEach, describe, expect, test } from "bun:test";
import { all } from "./load";
import { answers, applyViewDelta, begin, chosen, cx, DECKHAND, draw, EDITOR_KEYS, FILES, goOnClock, HARNESSES, Ide, keyboard, last, lib, looks, machineRows, model, mountedOnce, named, NOTHING, now, of, Overlays, press, PROJECT, ran, read, redraws, REPO, rev, rig, row, sent, SESSIONS, settle, setUi, show, start, state, stopClock, store, toasts, typed, view, VIEWS, watching } from "./ide";
beforeAll(stopClock);
afterAll(goOnClock);
beforeEach(begin);

test("the palette has each machine by name, with what it needs now, and asks for a port or a folder there", async () => {
  const machines = [{ no: 7, name: "box", status: "offline", action: "Connect" }, { no: 8, name: "mini", status: "online", action: "", hub_add_project: true }, { no: 9, name: "far", status: "needs_login", action: "Log in…" }, { no: 10, name: "raw", status: "not_installed", action: "Install…" }];
  const views = { ...VIEWS, workspaces: { ...VIEWS.workspaces, machines } };
  const rows = (allowed = {}) => machineRows({ workspaces: { machines, allowed } }).map((one: any) => one.label);
  expect(rows()).toEqual(["Connect to box", "Remove machine box", "Open web page on mini", "Add folder on mini", "Remove machine mini", "Log in to far", "Remove machine far", "Remove machine raw"]);
  expect(rows({ machine_remove: false, machine_login: false })).toEqual(["Connect to box", "Open web page on mini", "Add folder on mini"]);
  start(Overlays, { palette_open: true }, views);
  await settle();
  const choose = async (id: string) => (last(named("CommandPalette")[0], "on_run")(id, cx), await settle());
  await choose("machine-back:7");
  await choose("machine-remove:8");
  expect(sent).toEqual([{ type: "machine_connect", no: 7 }, { type: "machine_remove", no: 8 }]);
  await choose("machine-folder:8");
  view.asking.field.set_value("~/work");
  answers.add_project = () => ({ ok: false, error: "no such folder" });
  view.asking.submit(cx);
  await settle();
  // the core says it in a toast of its own (`route_toast`): here it is only at the field
  expect([sent.at(-1), view.asking.problem, toasts]).toEqual([{ type: "add_project", cwd: "~/work", machine: 8 }, "no such folder", []]);
});

test("the palette's way to an open question shows the Inspector, which has it", async () => {
  start(Overlays, { palette_open: true });
  await settle();
  last(named("CommandPalette")[0], "on_run")("answer_action_item", cx);
  await settle();
  expect([store.getState().ui.answer_open, sent.at(-1)]).toEqual([true, { type: "set_layout", right_open: true }]);
});

test.each(["undo_replace", "take_back", "restart_session_holder"])("the palette does %s by the press itself, before anything is waited for", async (id) => {
  start(Overlays, { palette_open: true });
  await settle();
  last(named("CommandPalette")[0], "on_run")(id, cx);
  expect(ran).toEqual([id]);
  await settle();
  expect(ran).toEqual([id]);
});

test.each([
  ["take_back", { core: { state: "viewed_elsewhere" } }, { core: { state: "connected" } }],
  ["restart_session_holder", { holder_restart: true }, {}],
  ["use_previous_core", { core: { state: "connected" } }, { core: { state: "offline" } }],
])("the palette has %s only while it can be done", (id, can, cannot) => {
  const has = (ui: any) => model.paletteItems({ ui, sessions: { open: [] }, workspaces: { items: [] } }).some((one: any) => one.id === id);
  expect([has(can), has(cannot)]).toEqual([true, false]);
});

describe("the overlays", () => {
  const open = async (ui: any = {}, views: any = VIEWS) => {
    start(Overlays, ui, views);
    await settle();
  };
  const layer = (name: string) => view.layers[name];
  const opened = () => Object.keys(view.layers).filter((name) => layer(name).is_open());
  const ui = () => store.getState().ui as any;
  const choose = async (name: string, id: string) => {
    layer(name).shown = false; // it has closed when it says what was chosen
    last(named("CommandPalette", layer(name))[0], "on_run")(id, cx);
    await settle();
  };

  test("take no room and send nothing while nothing is open", async () => {
    await open();
    expect(opened()).toEqual([]);
    const [root] = draw();
    expect(root.calls.map((call) => call.name)).toEqual(["absolute", "child", "child", "child", "child", "child", "child"]);
    expect(root.calls.slice(1).map((call) => call.args[0].drawn.component)).toEqual(["FormModal", "FormModal", "CommandPalette", "CommandPalette", "CommandPalette", "FormModal"]);
    expect(sent).toEqual([]);
    mountedOnce();
  });

  test("⌃Tab's list is there while the window says so, at the tab it says, and draws again for nothing else", async () => {
    const tab = (id: number, more: any = {}) => ({ id, title: `Tab ${id}`, session: 1, kind: "shell", ...more });
    const items = [...Array(30)].map((_, i) => tab(i + 1, i === 1 ? { kind: "editor", title: "a.rs", dirty: true } : i === 2 ? { waiting: true } : {}));
    await open({}, { ...VIEWS, tabs: { ...VIEWS.tabs, items } });
    const rows = () => named("HeldList").flatMap(({ calls }) => calls.filter(({ name }) => name === "option").map(({ args }) => [args[0], args[2]]));
    expect(rows()).toEqual([]);
    setUi({ tab_switcher: { tabs: [3, 2, 99, 1], at: 1 } });
    // (99 has closed, and the core's list has it no more)
    expect(rows()).toEqual([["Tab 3, waiting for you", false], ["a.rs, unsaved changes", true], ["Tab 1", false]]);
    const was = redraws;
    applyViewDelta({ type: "view.delta", rev: 1000, views: { status: { ...(VIEWS as any).status, left_width: 301 } } } as any);
    expect(redraws).toBe(was);
    // of many, those around the one it is at
    for (const [at, first, end] of [[0, 1, 12], [15, 10, 21], [29, 19, 30]]) {
      setUi({ tab_switcher: { tabs: items.map(({ id }) => id), at } });
      expect([rows().length, rows()[0][0], rows().at(-1)![0], rows().filter(([, chosen]) => chosen)]).toEqual([12, `Tab ${first}`, `Tab ${end}`, [[`Tab ${at + 1}`, true]]]);
    }
    setUi({ tab_switcher: null });
    expect([rows(), sent]).toEqual([[], []]);
  });

  test("the palette opens with its field, and its field goes with it", async () => {
    await open({ palette_open: true });
    expect(opened()).toEqual(["palette_open"]);
    layer("palette_open").shown = false; // Escape
    await settle();
    expect([opened(), "palette_open" in ui()]).toEqual([[], false]);
    setUi({ palette_open: true });
    await settle();
    expect(opened()).toEqual(["palette_open"]);
  });

  test("one closed and asked for again before it is drawn opens again", async () => {
    const at = (focus_widget: string, focus_target = "") => show({ navigation: { focus_widget, focus_target } });
    await open();
    for (const target of ["new_session", "new_chat"]) {
      at("");
      at("picker", target);
      await settle();
      expect([target, opened()]).toEqual([target, ["new_menu_open"]]);
      layer("new_menu_open").shown = false; // Escape
      await settle();
      expect([opened(), sent.at(-1)]).toEqual([[], { type: "set_focus", widget: "" }]);
    }
    at("");
    at("palette");
    at(""); // and one that is over before it is drawn does not
    await settle();
    expect(opened()).toEqual([]);
  });

  test("one that opened before the core knew takes its focus back, however early it closes", async () => {
    const at = (focus_widget: string, focus_target = "") => show({ navigation: { focus_widget, focus_target } });
    for (const [name, target] of [["palette_open", ""], ["quick_open", "open_file"]]) {
      await open();
      at("");
      sent.length = 0;
      setUi({ [name]: true, [`${name}_pending`]: true });
      await settle();
      expect([opened(), sent]).toEqual([[name], []]);
      let answer: any;
      answers.set_focus = () => new Promise((done) => (answer = done));
      layer(name).shown = false; // Escape, before the core said anything
      await settle();
      expect([opened(), sent]).toEqual([[], [{ type: "set_focus", widget: "" }]]);
      at("palette", target); // it says what was asked first
      await settle();
      expect(opened()).toEqual([]);
      at("");
      answer({ ok: true });
      delete answers.set_focus;
      await settle();
      expect([opened(), name in ui(), `${name}_pending` in ui()]).toEqual([[], false, false]);
      at("palette", target); // and later it opens as ever
      await settle();
      expect(opened()).toEqual([name]);
    }
  });

  test("a file the core opens shows the Explorer beside it, which leaves the keyboard to the file", async () => {
    await open({}, { ...VIEWS, desk: { ...VIEWS.desk, left_tab: "sessions" } });
    show({ desk: { ...VIEWS.desk, left_tab: "files" } });
    await settle();
    expect(ui()).toMatchObject({ ide_open: true, ide_tab: "explorer" });
    expect("explorer_ask" in ui()).toBe(false);
  });

  test("the palette has every section, real actions and the shortcuts of keys.json", async () => {
    await open({ palette_open: true });
    const items = layer("palette_open").items;
    expect([...new Set(items.map((item: any) => item.section))]).toEqual(["Navigation", "Sessions", "Tabs", "IDE and files", "Editor", "Git and changes", "Layout", "Themes", "Settings", "Developer", "Open sessions"]);
    expect(items.filter((item: any, i: number) => items.findIndex((one: any) => one.id === item.id) !== i)).toEqual([]);
    const actions = DECKHAND.slice(DECKHAND.indexOf("type ActionId ="), DECKHAND.indexOf("export interface Commands"));
    const own = items.filter((item: any) => !model.jump(item.id));
    expect(own.filter((item: any) => !(item.id in model.OPENS) && !actions.includes(`"${item.id}"`))).toEqual([]);
    // an editor's own keys are in no keys.json
    const keys = { ...JSON.parse(read("keys.json")), ...Object.fromEntries(EDITOR_KEYS.map(([id, , shortcut]: string[]) => [id, shortcut])) };
    expect(own.filter((item: any) => item.shortcut !== keys[item.id]).map((item: any) => [item.id, item.shortcut, keys[item.id]])).toEqual([]);
    expect(items.filter((item: any) => item.section === "Open sessions").map((item: any) => [item.label, item.detail])).toEqual([["Fix the handshake", "deckhand · Codex"]]);
  });

  describe("⌘K starts and stops as the buttons do", () => {
    const CHATS = { id: 4, label: "Chats", machine: 0, group: "chats", cwd: "/me/Chats" };
    const FAR = { ...PROJECT, id: 6, display: "far", machine: 8, launch_revision: "r" };
    const run = async (id: string, views: any = {}) => {
      sent.length = ran.length = 0;
      await open({ palette_open: true }, { ...VIEWS, workspaces: { ...VIEWS.workspaces, items: [PROJECT, CHATS, FAR] }, ...views });
      await choose("palette_open", id);
    };
    const on = (selected: number) => ({ workspaces: { selected, items: [PROJECT, CHATS, FAR], machines: [{ no: 8, name: "box" }] } });
    const question = () => named("ConfirmModal").find((one) => one.args[0].is_open());
    const waiting = (count: number, more: any = {}) => ({ status: { active_tab: 80 }, tabs: { items: [{ id: 80, session: 8, kind: "claude", machine: 0, held_texts: { count }, ...more }] } });

    test("a new chat is outside the projects, with the last agent", async () => {
      await run("new_chat");
      expect([sent, opened()]).toEqual([[{ type: "new_claude_session", project_id: 4 }], []]);
      await run("new_chat", { workspaces: { selected: 1, items: [PROJECT] } });
      expect([sent, toasts]).toEqual([[], [["The Chats folder is not available", "danger"]]]);
    });

    test("a new session is on the selected project, on its own machine", async () => {
      await run("new_session", on(1));
      expect([sent, opened(), view.project.value()]).toEqual([[], ["new_menu_open"], "1"]);
      await run("new_session", on(6));
      expect([sent, opened()]).toEqual([[{ type: "new_chat", project_id: 6, launch_revision: "r" }], []]);
    });

    test("the form says it when the selected project is not one of its own; a new chat's is on Chats", async () => {
      const says = () => named("Text").some((one) => String(one.args[0]).includes("“far” is on another machine"));
      for (const [focus_target, selected, project, said] of [["new_session", 6, "1", true], ["new_session", 1, "1", false], ["new_chat", 6, "4", false]] as const) {
        await open({}, { ...VIEWS, ...on(selected), navigation: { focus_widget: "picker", focus_target } });
        expect([focus_target, opened(), view.project.value(), says()]).toEqual([focus_target, ["new_menu_open"], project, said]);
      }
    });

    test("what cannot be taken back is always asked about, in words that hold for whatever is there at the yes", async () => {
      const jobs = (...running: boolean[]) => ({ jobs: { items: running.map((on, i) => ({ id: `${i}`, running: on })) } });
      const STOP = [["Stop all running jobs?", "Every job that runs now will be stopped, whatever it is at."], { type: "job_stop" }] as const;
      const DROP = [["Drop the waiting messages?", "Every message that waits for Claude in this tab will be dropped, and not sent."], { type: "claude_held", tab_id: 80, op: "drop" }] as const;
      for (const [id, views, [words, command], later] of [
        ["jobs_stop_all", jobs(true, false), STOP, jobs(true, true)],
        ["jobs_stop_all", jobs(true), STOP, jobs(false)],
        ["claude_held_drop", waiting(1), DROP, waiting(2)],
        ["claude_held_drop", waiting(0, { machine: 8 }), DROP, waiting(0)], // how many wait there is not known here
        ["claude_held_drop", waiting(1), DROP, { status: { active_tab: 81 }, tabs: { items: [{ id: 81, kind: "claude" }] } }], // its own tab, gone or not
      ] as const) {
        await run(id, views);
        expect([id, question()!.args.slice(1), sent, ran]).toEqual([id, [...words], [], []]);
        show(later);
        await settle();
        expect([id, question()!.args.slice(1), sent, ran]).toEqual([id, [...words], [], []]);
        const yes = last(question(), "on_confirm");
        question()!.args[0].dismiss();
        await settle();
        expect([id, question(), sent]).toEqual([id, undefined, []]); // no
        yes(cx);
        await settle();
        expect([id, sent, ran]).toEqual([id, [command], []]);
      }
    });

    test("it is about the tab that was in front when it was chosen, not one that came there since", async () => {
      let answer: any;
      answers.set_focus = () => new Promise((done) => (answer = done));
      await run("claude_held_drop", { ...waiting(1), navigation: { focus_widget: "palette" } });
      show({ status: { active_tab: 81 }, tabs: { items: [...waiting(1).tabs.items, { id: 81, kind: "claude", held_texts: { count: 5 } }] } });
      answer({ ok: true });
      delete answers.set_focus;
      await settle();
      last(question(), "on_confirm")(cx);
      await settle();
      expect(sent.at(-1)).toEqual({ type: "claude_held", tab_id: 80, op: "drop" });
    });

    test("with nothing to stop or drop it says so, and sends nothing", async () => {
      for (const [id, views, said] of [
        ["jobs_stop_all", { jobs: { items: [{ id: "a", running: false }] } }, "No job runs"],
        ["jobs_stop_all", { jobs: { items: [] } }, "No job runs"],
        ["claude_held_drop", waiting(0), "No message waits for Claude"],
        ["claude_held_drop", waiting(0, { kind: "shell" }), "“Claude: drop the waiting messages” cannot be done here now"],
      ] as const) {
        toasts.length = 0;
        await run(id, views);
        expect([id, sent, ran, question(), toasts]).toEqual([id, [], [], undefined, [[said, "info"]]]);
      }
    });

    test("the form is on the project it was opened for, also one that is hidden", async () => {
      const HIDDEN = { ...PROJECT, id: 9, display: "tidied", hidden: true };
      const items = [PROJECT, HIDDEN, { ...HIDDEN, id: 10 }];
      const shown = () => [view.project.value(), view.project.options.map((one: any) => one.value)];
      await open({ new_menu_open: true }, { ...VIEWS, workspaces: { selected: 9, items } });
      expect(shown()).toEqual(["9", ["1", "9"]]);
      show({ workspaces: { selected: 1, items } }); // something else selects another meanwhile
      await settle();
      expect(shown()).toEqual(["9", ["1", "9"]]);
    });

    test("whatever is typed, there is the way to ⌘P, which has the projects by name", async () => {
      await run("open_file");
      const { items } = layer("palette_open");
      expect(items.filter((one: any) => one.always).map((one: any) => [one.id, one.detail])).toEqual([["open_file", "By its name, with a line of it; or a session or a project"]]);
      expect(model.foundItems({ ...VIEWS, ...on(1) }, "deck", []).map((one: any) => one.id)).toContain("project:1");
    });
  });

  describe("Go to file", () => {
    const tabs = { items: [{ id: 41, kind: "editor", title: "lib.rs", set: "ide", session: 7 }, { id: 42, kind: "markdown", title: "a.md", set: "ide", session: 7 }, { id: 70, kind: "pi", title: "pi", session: 7 }] };
    const start = (active_tab = 41, ui: any = {}) => open({ quick_open: true, ...ui }, { ...VIEWS, tabs, desk: { ...VIEWS.desk, active_tab } });
    const palette = () => layer("quick_open");
    const type = async (text: string) => (last(named("CommandPalette", palette())[0], "on_type")(text, cx), await settle());
    const file = (rel: string, more: any = {}) => ({ path: `${REPO}/${rel}`, name: rel.split("/").at(-1), folder: rel.split("/").slice(0, -1).join("/"), at: [], recent: false, ...more });
    const answer = async (said: any) => (looks.at(-1)!.say(said), await settle());
    const listed = () => palette().items.map((one: any) => [one.section, one.label]);

    test("closing it stops what is looked up, and opened again it looks anew", async () => {
      await start();
      const [first] = looks;
      palette().shown = false;
      await settle();
      expect(first.stopped).toBe(true);
      setUi({ quick_open: true });
      await settle();
      first.say(null); // what was stopped ends, and says nothing
      await settle();
      expect([looks.length, looks[1]?.stopped]).toEqual([2, false]);
      await answer({ files: [file("src/a.rs")] });
      expect(listed()).toContainEqual(["Files", "a.rs"]);
    });
    const beside = async (id: string) => {
      palette().shown = false;
      last(named("CommandPalette", palette())[0], "on_aside")(id, cx);
      await settle();
    };

    test("with nothing typed: the files the user was in, sessions, projects, and the other files", async () => {
      await start();
      expect(looks.map((one) => one.request)).toEqual([{ type: "files", root: REPO, text: "", most: 50 }]);
      expect([sent, palette().settled]).toEqual([[], 0]); // the core is asked for nothing
      await answer({ files: [file("src/a.rs", { recent: true }), file("README.md")] });
      expect(listed()).toEqual([["Recent files", "a.rs"], ["Open sessions", "Fix the handshake"], ["Projects", "deckhand"], ["Files", "README.md"]]);
      expect([palette().settled, palette().items.some((one: any) => "at" in one)]).toEqual([1, false]);
      for (const [id, command] of [["session:8", { type: "focus_session", session: 8 }], ["project:1", { type: "select_project", project_id: 1 }]] as const) {
        await start();
        await choose("quick_open", id);
        expect(sent.at(-1)).toEqual(command);
      }
    });

    test("why no files are listed is said among the rest, and is nothing to choose", async () => {
      await start();
      await answer({ files: [], error: "Files are not listed here" });
      expect(palette().items[0]).toEqual({ id: "none", label: "Files are not listed here", section: "Files", disabled: true });
      expect(listed()).toContainEqual(["Open sessions", "Fix the handshake"]);
    });

    test("what is typed is looked up one at a time, and only the last of it is shown", async () => {
      await start();
      for (const text of ["m", "ma", "main"]) await type(text);
      expect(looks).toHaveLength(1);
      await answer({ files: [file("old.rs")] });
      expect([looks.map((one) => one.request.text), palette().items, palette().settled]).toEqual([["", "main"], [], 0]);
      await answer({ files: [file("src/main.rs", { at: [[0, 4]] }), file("main/b.rs")] });
      expect(palette().items.slice(0, 2)).toEqual([
        { id: `file:${REPO}/src/main.rs`, label: "main.rs", section: "Files", detail: "src", at: [0, 4] },
        { id: `file:${REPO}/main/b.rs`, label: "b.rs", section: "Files", detail: "main", at: [] }, // its folder matched
      ]);
      // the sessions and projects are still there, for the palette to find
      expect(listed().slice(2)).toEqual([["Open sessions", "Fix the handshake"], ["Projects", "deckhand"]]);
    });

    test("a file opens at its line and column, and with ⌘ beside the one there", async () => {
      await start();
      await answer({ files: [] });
      await type("main:12:5");
      expect(looks.at(-1)!.request.text).toBe("main");
      await answer({ files: [file("a:b.rs")] });
      answers.open_file = () => ({ ok: true, created_id: 50 });
      await choose("quick_open", `file:${REPO}/a:b.rs`);
      expect([of("open_file"), of("split_pane"), opened()]).toEqual([[{ type: "open_file", path: `${REPO}/a:b.rs`, line: 12, col: 5 }], [], []]);
      await start();
      await answer({ files: [file("b.rs")] });
      await beside(`file:${REPO}/b.rs`);
      expect([of("open_file").at(-1), of("split_pane")]).toEqual([{ type: "open_file", path: `${REPO}/b.rs` }, [{ type: "split_pane", direction: "right", tab_id: 50 }]]);
    });

    test("a line alone is one of the file on screen", async () => {
      for (const [tab, command] of [[41, { type: "goto", tab_id: 41, line: 120, col: 3 }], [42, { type: "markdown_scroll", tab_id: 42, line: 120 }]] as const) {
        await start(tab);
        await answer({ files: [] });
        await type(":120:3");
        await answer({ files: [] });
        expect(palette().items.map((one: any) => [one.label, one.disabled])).toEqual([["Go to line 120, column 3", false]]);
        await choose("quick_open", "line:");
        expect(sent.splice(0)).toEqual([command]);
      }
      await start(70); // an agent's tab
      await answer({ files: [] });
      await type(":7");
      await answer({ files: [] });
      expect(palette().items.map((one: any) => [one.label, one.detail, one.disabled])).toEqual([["Go to line 7", "No file is on screen", true]]);
    });

    test("@ is a symbol of the file on screen, from ⇧⌘O too", async () => {
      const symbols = [{ name: "Thing", kind: "struct", line: 3, column: 8, depth: 0 }, { name: "new", kind: "method", line: 9, column: 5, depth: 1, detail: "Thing" }];
      await start(41, { quick_open_text: "@" });
      expect([palette().query, looks.at(-1)!.request, "quick_open_text" in ui()]).toEqual(["@", { type: "symbols", tab: 41 }, false]);
      await answer({ symbols });
      expect(palette().items.map((one: any) => [one.label, one.detail])).toEqual([["Thing", "struct · line 3"], ["new", "method · Thing · line 9"]]);
      expect(looks.at(-1)!.stopped).toBe(true);
      const { settled } = palette();
      await type("@ne"); // the palette finds it itself
      expect([looks.length, palette().settled]).toEqual([1, settled + 1]);
      await choose("quick_open", "symbol:1");
      expect(sent.splice(0)).toEqual([{ type: "goto", tab_id: 41, line: 9, col: 5 }]);
      await start(42, { quick_open_text: "@" });
      await answer({ symbols: Array.from({ length: 2000 }, (_, i) => ({ name: `h${i}`, kind: "heading", line: i + 1, column: 1, depth: 0 })) });
      expect(palette().items).toHaveLength(2000);
      await choose("quick_open", "symbol:1999");
      expect(sent).toEqual([{ type: "markdown_scroll", tab_id: 42, line: 2000 }]);
      await start(70, { quick_open_text: "@" });
      expect([looks.filter((one) => one.request.type === "symbols").length, palette().items]).toEqual([2, []]);
    });

    test("an answer after it closed is dropped, and it opens empty", async () => {
      await start();
      palette().shown = false; // Escape
      await settle();
      await answer({ files: [file("late.rs")] });
      expect([palette().items, opened()]).toEqual([[], []]);
      setUi({ quick_open: true });
      await settle();
      expect(looks.at(-1)!.request.text).toBe("");
    });

    test("what is typed is words, a line and a column", () => {
      const plan = (text: string, line = 0, col = 0) => ({ text, line, col });
      expect(["main.rs:120", "main.rs:", "main.rs:12:5", ":7", "a b", " x: ", "a:b:3", ""].map(model.findPlan)).toEqual([
        plan("main.rs", 120), plan("main.rs"), plan("main.rs", 12, 5), plan("", 7), plan("a b"), plan("x"), plan("a:b", 3), plan(""),
      ]);
    });
  });

  test("an item runs its action, opens its part of the window, or shows its session", async () => {
    await open({ palette_open: true });
    await choose("palette_open", "split_right");
    expect([ran, sent, "palette_open" in ui()]).toEqual([["split_right"], [], false]);
    for (const [id, fields] of Object.entries<any>(model.OPENS)) {
      setUi({ palette_open: true });
      await settle();
      await choose("palette_open", id);
      expect([id, Object.fromEntries(Object.keys(fields).map((field) => [field, ui()[field]]))]).toEqual([id, fields]);
      setUi({ quick_open: null, new_menu_open: null, folder_open: null });
      layer("quick_open").shown = layer("folder_open").shown = false;
      await settle();
    }
    expect(ran).toEqual(["split_right"]);
    await choose("palette_open", "session:8");
    expect(sent.at(-1)).toEqual({ type: "focus_session", session: 8 });
  });

  test("one that goes leaves what is over it, and what is typed there", async () => {
    await open({ welcome_open: true });
    setUi({ new_menu_open: true });
    await settle();
    view.title.set_value("Audit");
    setUi({ welcome_open: false });
    await settle();
    expect([opened(), view.title.value(), ui().new_menu_open]).toEqual([["new_menu_open"], "Audit", true]);
  });

  test("the core's picker of projects is not the new session's form", async () => {
    await open({}, { ...VIEWS, navigation: { focus_widget: "picker", focus_target: "projects" } });
    expect([opened(), sent, model.opensFor("picker", "projects")]).toEqual([[], [], ""]);
    for (const target of ["", "new", "choose", "new_session", "new_chat", "add_project"]) expect([target, model.opensFor("picker", target)]).toEqual([target, "new_menu_open"]);
  });

  test("Open in IDE… opens a project's files, a folder's, or one the Mac's chooser gives", async () => {
    const workspaces = { ...VIEWS.workspaces, recent_folders: [{ id: "@1", label: "site", path: "/work/site" }, { id: "@2", label: "gone", path: "/gone", missing: true }, { id: "@3", label: "deckhand", path: REPO }] };
    const start = async () => {
      await open({}, { ...VIEWS, workspaces, desk: { ...VIEWS.desk, left_tab: "sessions" }, navigation: { focus_widget: "picker", focus_target: "open_folder" } });
      sent.length = 0;
    };
    await start();
    expect(opened()).toEqual(["folder_open"]);
    expect(layer("folder_open").items.map((item: any) => [item.section, item.label, item.always ?? false])).toEqual([["Projects", "deckhand", false], ["Recent folders", "site", false], ["Another folder", "Browse…", true]]);
    await choose("folder_open", `browse:${REPO}`);
    expect([sent, ui()]).toEqual([[{ type: "set_focus", widget: "" }], { ide_open: true, ide_tab: "explorer", ide_root: REPO }]);
    for (const [picked, id, path] of [[null, "folder:/work/site", "/work/site"], ["/me/new", "browse", "/me/new"], [null, "browse", ""]] as const) {
      rig.chosen = picked;
      await start();
      await choose("folder_open", id);
      expect([id, of("open_workspace"), ui().ide_open === true]).toEqual([id, path ? [{ type: "open_workspace", path }] : [], path !== ""]);
    }
    await start();
    answers.open_workspace = () => ({ ok: false, error: "Your home folder is no workspace" });
    await choose("folder_open", "folder:/work/site");
    expect([ui().ide_open, toasts.at(-1)]).toEqual([undefined, ["Your home folder is no workspace", "danger"]]);
  });

  test("a shortcut's focus opens its layer, and is given back before what was chosen runs", async () => {
    await open();
    for (const [focus, name] of [[{ focus_widget: "palette" }, "palette_open"], [{ focus_widget: "palette", focus_target: "open_file" }, "quick_open"], [{ focus_widget: "picker", focus_target: "new" }, "new_menu_open"]] as [any, string][]) {
      show({ navigation: focus });
      await settle();
      expect([name, opened(), ui()[name]]).toEqual([name, [name], true]);
      if (name === "new_menu_open") layer(name).leave();
      else await choose(name, "settings");
      await settle();
      expect(sent).toEqual([{ type: "set_focus", widget: "" }]);
      show({ navigation: { focus_widget: "" } });
      await settle();
      expect(opened()).toEqual([]);
      sent.length = 0;
    }
    show({ navigation: { focus_widget: "project_search" } });
    await settle();
    expect(ui()).toMatchObject({ ide_open: true, ide_tab: "search" });
  });

  test("the project's search has the keyboard every time it is asked for", async () => {
    await open();
    answers.set_focus = ({ widget }) => (show({ navigation: { focus_widget: widget } }), { ok: true });
    const ide = new Ide();
    ide.init(undefined, cx);
    const after = async () => {
      await settle();
      if (ui().ide_open) ide.render(cx); // as the layout has it: closed, it is not drawn
      await settle();
      return ide.search.words.focused;
    };
    const shortcut = () => (show({ navigation: { focus_widget: "project_search" } }), after());
    expect(await shortcut()).toBe(1);
    expect(await shortcut()).toBe(2); // the keyboard was in another pane
    setUi({ ide_open: false });
    expect(await after()).toBe(2);
    expect(await shortcut()).toBe(3);
    await choose("palette_open", "search_project");
    expect(await after()).toBe(4);
  });

  test("while all are closed nothing the core says draws them again", async () => {
    await open();
    const values = () => watching.map((one) => one.select(store.getState()));
    const news = [
      { sessions: { ...VIEWS.sessions, open: SESSIONS.map((one) => ({ ...one, shown_at: 100 })) } },
      { workspaces: { selected: 2, items: [PROJECT, { ...PROJECT, id: 2 }], recent_folders: [{ id: "@1", label: "site", path: "/work/site" }] } },
      { settings: { last_harness: "pi", harnesses: HARNESSES.slice(1) } },
      { files: { ...FILES, root: "/other", visible: [] }, docs: { items: [] } },
    ];
    expect(watching.length).toBeGreaterThan(8);
    for (const [name, drawn] of [["", false], ["new_menu_open", true]] as const) {
      show(VIEWS);
      if (name) setUi({ [name]: true });
      await settle();
      rig.redraws = 0;
      for (const views of news.slice(0, 3)) {
        const before = values();
        const count = redraws;
        show(views);
        if (!drawn) expect(values().map((value, i) => [i, value === before[i]])).toEqual(before.map((_, i) => [i, true]));
        expect([Object.keys(views), redraws > count]).toEqual([Object.keys(views), drawn]);
      }
      const count = redraws;
      show(news[3]);
      expect(redraws).toBe(count);
    }
  });

  test("opening the Explorer leaves the core on sessions, and turning Files on shows the Explorer", async () => {
    const left = (left_tab: string) => show({ desk: { ...VIEWS.desk, left_tab } });
    await open({}, { ...VIEWS, desk: { ...VIEWS.desk, left_tab: "sessions" } });
    setUi({ ide_open: true });
    await settle();
    expect(sent).toEqual([]);
    setUi({ ide_open: false });
    await settle();
    expect(sent).toEqual([]);
    left("files"); // shift-cmd-e
    await settle();
    expect([ui().ide_open, ui().ide_tab, sent.length]).toEqual([true, "explorer", 0]);
    setUi({ ide_open: false });
    await settle();
    expect(sent.map((one) => one.tab)).toEqual(["sessions"]);
    // another page of the core's is left as it is
    left("jobs");
    await settle();
    expect(sent).toHaveLength(1);
  });

  describe("a new session", () => {
    const submit = async () => {
      last(named("FormModal", layer("new_menu_open"))[0], "on_submit")(cx);
      await settle();
    };
    const pick = (name: string) => last(row(name), "on_click")({}, cx);
    const disabled = () => last(named("FormModal", layer("new_menu_open"))[0], "submit_disabled");

    test("starts each harness with its own command, in the project picked", async () => {
      const starts = {
        pi: { type: "new_chat", project_id: 1 },
        "Claude Code": { type: "new_claude_session", project_id: 1 },
        Copilot: { type: "new_claude_session", project_id: 1, harness: "copilot" },
        Shell: { type: "new_shell_tab", session: 7 },
        Browser: { type: "browser_open", session: 7, url: "localhost:3000" },
      };
      const ready = { ...VIEWS, settings: { ...VIEWS.settings, harnesses: HARNESSES.map((one) => ({ ...one, installed: one.id !== "codex" })) } };
      for (const [name, command] of Object.entries(starts)) {
        sent.length = 0;
        await open({ new_menu_open: true }, ready);
        expect(view.project.options).toEqual([{ value: "1", label: `deckhand · ${REPO}` }]);
        expect(view.project.value()).toBe("1");
        pick(name);
        view.address.set_value("localhost:3000");
        mountedOnce();
        await submit();
        expect([name, sent[0]]).toEqual([name, command]);
        expect([opened(), "new_menu_open" in ui()]).toEqual([[], false]);
      }
    });

    test("offers what is installed, and starts with the last one used", async () => {
      await open({ new_menu_open: true });
      const form = all(view.newSession()).filter((one) => one.component === "StatusPill");
      expect(form.map((one) => one.args)).toEqual([["success", "Installed 1.2.0"], ["warning", "Update needed"], ["danger", "Missing"], ["success", "Installed 1.5.25"], ["info", "Checking"], ["success", "Built in"], ["success", "Built in"]]);
      expect(["pi", "Claude Code", "Codex"].map((name) => last(row(name), "selected"))).toEqual([false, true, false]);
      expect(last(row("Codex"), "disabled")).toBe(true);
      expect(model.defaultHarness({ last_harness: "codex", harnesses: HARNESSES })).toBe("pi");
    });

    test("Antigravity is given no title and no prompt, as nothing is typed into it", async () => {
      await open({ new_menu_open: true });
      const asked = () => [...named("TextArea", view.prompt), ...named("Input", view.title)].length;
      expect(asked()).toBe(2);
      view.title.set_value("Audit");
      view.prompt.set_value("Go");
      pick("Antigravity");
      expect(asked()).toBe(0);
      answers.new_claude_session = () => ({ ok: true, created_id: 9 });
      await submit();
      expect([sent, view.starting]).toEqual([[{ type: "new_claude_session", project_id: 1, harness: "agy" }], []]);
    });

    test("a folder from the Mac's chooser becomes a project at once", async () => {
      await open({ new_menu_open: true });
      answers.add_project = () => ({ ok: true, created_id: 5 });
      rig.chosen = "/work/site";
      press("new-browse");
      await settle();
      expect(of("add_project")).toEqual([{ type: "add_project", cwd: "/work/site" }]);
    });

    test("a shell needs a session to open in", async () => {
      await open({ new_menu_open: true }, { ...VIEWS, sessions: { open: [SESSIONS[2]] } });
      expect(disabled()).toBe(false);
      pick("Shell");
      expect(disabled()).toBe(true);
      await submit();
      expect(sent).toEqual([]);
    });

    test("a folder becomes a project, and is the one picked", async () => {
      await open({ new_menu_open: true });
      answers.add_project = () => (show({ workspaces: { ...VIEWS.workspaces, items: [PROJECT, { ...PROJECT, id: 5, display: "site", cwd: "/work/site" }] } }), { ok: true, created_id: 5 });
      rig.chosen = null;
      press("new-browse");
      await settle();
      expect(sent).toEqual([]);
      view.folder.set_value(" /work/site ");
      press("new-add");
      await settle();
      expect(sent).toEqual([{ type: "add_project", cwd: "/work/site" }]);
      expect([view.project.value(), view.folder.value()]).toEqual(["5", ""]);
      await submit();
      expect(sent.at(-1)).toEqual({ type: "new_claude_session", project_id: 5 });
    });

    test("pi hears its name and prompt when it is up, once", async () => {
      await open({ new_menu_open: true });
      const session = { id: 9, project: 1, title: "", agent: "pi", home: false, active_tab: 90, pi_session_id: "pi-9", pi_rename: false };
      answers.new_chat = () => (show({ sessions: { open: [...SESSIONS, session] } }), { ok: true, created_id: 9 });
      pick("pi");
      view.title.set_value("Audit");
      view.prompt.set_value("Check the lockfiles");
      await submit();
      expect(sent.map((one) => one.type)).toEqual(["new_chat"]);
      for (let i = 0; i < 2; i++) {
        show({ sessions: { open: [...SESSIONS, { ...session, pi_rename: true, shown_at: i }] } });
        await settle();
      }
      expect(sent.slice(1)).toEqual([{ type: "pi_rename", pi_session_id: "pi-9", name: "Audit" }, { type: "pi_prompt", tab_id: 90, text: "Check the lockfiles" }]);
    });

    test("another agent gets its prompt at once, which the core holds, and its name when the core knows its conversation, once", async () => {
      const ready = { ...VIEWS, settings: { ...VIEWS.settings, harnesses: HARNESSES.map((one) => ({ ...one, installed: true })) } };
      for (const [name, harness] of [["Claude Code", "claude"], ["Codex", "codex"], ["Copilot", "copilot"]]) {
        await open({ new_menu_open: true }, ready);
        sent.length = 0;
        const session = { id: 9, project: 1, title: "", agent: "claude", harness, home: false, active_tab: 90, pi_session_id: "" };
        const now = async (fields: any) => (show({ sessions: { open: [...SESSIONS, { ...session, ...fields }] } }), await settle());
        answers.new_claude_session = () => (show({ sessions: { open: [...SESSIONS, session] } }), { ok: true, created_id: 9 });
        pick(name);
        view.title.set_value("Audit");
        view.prompt.set_value("Go");
        await submit();
        rig.redraws = 0;
        await now({ shown_at: 1 });
        expect([name, sent.slice(1)]).toEqual([name, [{ type: "claude_prompt", tab_id: 90, text: "Go" }]]);
        if (harness === "copilot") {
          await now({ pi_session_id: "cl-new" }); // its id is there before its conversation is in the history
          expect(of("claude_rename")).toEqual([]);
        }
        for (const shown_at of [2, 3]) await now({ pi_session_id: "cl-new", transcript: false, shown_at });
        expect([name, sent.slice(2)]).toEqual([name, [{ type: "claude_rename", claude_session_id: "cl-new", title: "Audit" }]]);
        expect([view.starting, view.unfollow, redraws]).toEqual([[], undefined, 0]);
      }
    });

    test("a session that is closed before it has its conversation is not waited for", async () => {
      await open({ new_menu_open: true });
      const session = { id: 9, project: 1, agent: "claude", active_tab: 90, pi_session_id: "" };
      answers.new_claude_session = () => (show({ sessions: { open: [...SESSIONS, session] } }), { ok: true, created_id: 9 });
      view.title.set_value("Audit");
      await submit();
      expect([view.starting.length, typeof view.unfollow]).toEqual([1, "function"]);
      show({ sessions: { open: SESSIONS } });
      expect([view.starting, view.unfollow, of("claude_rename")]).toEqual([[], undefined, []]);
    });

    test("opens on the project the sidebar is on, each time, and keeps what is picked while it is open", async () => {
      const items = [PROJECT, { ...PROJECT, id: 5, display: "site", cwd: "/work/site" }];
      const on = (selected: number, more: any[] = []) => show({ workspaces: { ...VIEWS.workspaces, selected, items: [...items, ...more] } });
      const reopen = async () => (setUi({ new_menu_open: true }), await settle(), view.project.value());
      await open();
      on(1);
      const { focused } = view.title;
      expect(await reopen()).toBe("1");
      expect(view.title.focused).toBe(focused + 1); // Enter starts it
      setUi({ new_menu_open: false });
      await settle();
      on(5);
      expect(await reopen()).toBe("5");
      view.project.set_value("1");
      on(5, [{ ...PROJECT, id: 6, display: "new" }]);
      await settle();
      expect([view.project.options.length, view.project.value()]).toEqual([3, "1"]);
      layer("new_menu_open").leave();
      await settle();
      expect(await reopen()).toBe("5");
      await submit();
      expect(of("new_claude_session")).toEqual([{ type: "new_claude_session", project_id: 5 }]);
    });

    test("a refusal is said and keeps the form; a draft is not dropped unasked", async () => {
      await open({ new_menu_open: true });
      answers.new_claude_session = () => ({ ok: false, error: "the folder is gone" });
      view.title.set_value("Audit");
      await submit();
      expect([toasts, opened(), view.title.value()]).toEqual([[["the folder is gone", "danger"]], ["new_menu_open"], "Audit"]);
      setUi({ new_menu_open: false });
      await settle();
      expect([opened(), ui().new_menu_open]).toEqual([["new_menu_open"], true]);
      view.title.set_value("");
      setUi({ new_menu_open: false });
      await settle();
      expect([opened(), "new_menu_open" in ui()]).toEqual([[], false]);
    });
  });

  describe("the welcome", () => {
    const EMPTY = { ...VIEWS, ...NOTHING, desk: { left_tab: "sessions" }, workspaces: { items: [], recent_folders: [{ id: "@1", label: "site", path: "/work/site" }, { id: "@2", label: "gone", path: "/work/gone", missing: true }] } };

    /** What was sent that does something: it reads what the core would install, too. */
    const told = () => sent.filter(({ type }) => type !== "get_state");

    test("the core opens it, whatever there is or is not on the desk", async () => {
      for (const views of [EMPTY, VIEWS]) {
        await open({}, views);
        expect(opened()).toEqual([]);
        await open({ welcome_open: true }, views);
        expect(opened()).toEqual(["welcome"]);
      }
    });

    test("the core hears that it closed, wherever its focus is by then: it opens it by itself no more", async () => {
      await open({}, { ...VIEWS, desk: { left_tab: "sessions" } });
      for (const focus_widget of ["setup", ""]) {
        sent.length = 0;
        show({ navigation: { focus_widget } });
        setUi({ welcome_open: true });
        await settle();
        expect(opened()).toEqual(["welcome"]);
        view.layers.welcome.close();
        await settle();
        expect([opened(), ui(), told()]).toEqual([[], {}, [{ type: "setup_sheet", open: false }]]);
        show({ navigation: { focus_widget: "" } });
      }
    });

    test("a recent folder or a typed one becomes a project", async () => {
      for (const add of [() => last(row("Add site"), "on_click")({}, cx), () => (view.welcomeFolder.set_value("/work/site"), last(named("FormModal", layer("welcome"))[0], "on_submit")(cx))]) {
        sent.length = 0;
        answers.add_project = () => ({ ok: true, created_id: 5 });
        await open({ welcome_open: true }, EMPTY);
        expect(row("Add gone")).toBeUndefined();
        add();
        await settle();
        expect([told(), opened()]).toEqual([[{ type: "add_project", cwd: "/work/site" }, { type: "setup_sheet", open: false }], []]);
      }
      await open({ welcome_open: true }, EMPTY);
      rig.chosen = "/work/site";
      press("welcome-browse");
      await settle();
      press("welcome-open");
      await settle();
      expect(sent.at(-2)).toEqual({ type: "open_workspace", path: "/work/site" });
    });
  });
});
