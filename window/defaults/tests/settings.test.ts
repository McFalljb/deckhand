// Settings: its frame, its search, its forms and what comes late. (What draws them: settings.ts.)
import { beforeEach, describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { lint } from "../../../scripts/check-ui-kit.mjs";
import { all, type Drawn, last, load, made } from "./load";
import { ACTIONS, at, begin, cards, changes, chosen, command, COMMANDS, CORE, cx, DETAILS, does, draw, EDITOR_KEYS, element, escape, field, FILES, fill, focus, focuses, folder, harness, harnessState, hold, ICONS, ids, index, layers, MORE, mounted, named, now, open, overlay, PAGES, PANEL, placeFor, press, question, ran, read, readLimit, redrawn, REGISTRY, replies, REPLIES, RETIRED, rig, save, SCENES, scope, search, select, sent, Settings, settings, settle, setUi, shell, SHORTCUTS, start, state, steps, stepText, sure, toasts, tool, update, view, watches, WIDTHS } from "./settings";
beforeEach(begin);

describe("the panel's files", () => {
  test("the manifest puts it over the window", () => {
    expect(JSON.parse(readFileSync(`${PANEL}/panel.json`, "utf8"))).toEqual({ slot: "overlays", order: 30, not_yet: true });
    expect(JSON.stringify(JSON.parse(read("layouts/main.json")).layers)).toContain('"overlays"');
  });

  test("every script keeps to the kit, with no exception", () => {
    expect(FILES).toContain("main.js");
    for (const file of FILES) {
      const source = readFileSync(`${PANEL}/${file}`, "utf8");
      expect([file, lint(source, file)]).toEqual([file, []]);
      expect(source).not.toContain("kit-lint-allow");
      for (const [, module] of source.matchAll(/from "([^"]+)"/g)) expect(["deckhand", "deckhand-ui", "gpui-kit", "../../lib/words.js", "../modals/chrome.js", "../modals/folder.js", ...FILES.map((name) => `./${name}`)]).toContain(module);
    }
  });

  test("the shortcuts are those of keys.json, in the words of the window's own actions", () => {
    const rows = SHORTCUTS.flatMap(([, rows]: any) => rows);
    expect(Object.fromEntries(rows.map(([id, , keys]: string[]) => [id, keys]))).toEqual(JSON.parse(read("keys.json")));
    const labels = new Map([...read("../crates/deckhand-kit/src/actions.rs").matchAll(/^\s*a\("(\w+)", "((?:[^"\\]|\\.)*)"/gm)].map(([, id, label]) => [id, label]));
    for (const [id, label] of [...rows, ...EDITOR_KEYS]) expect([id, label]).toEqual([id, labels.get(id)]);
    // an editor's own keys: the first of each in COMMANDS, but those the menus have too
    const own = [...read("../crates/deckhand-kit/src/code/mod.rs").matchAll(/row\(C::\w+, "(\w+)", &\["((?:[^"\\]|\\.)*)"/g)].map(([, id, keys]) => [id, keys.replace("\\\\", "\\")]);
    const same = (keys: string) => keys.split(/-(?=.)/).sort().join();
    const menus = new Map(rows.map(([id, , keys]: string[]) => [id, same(keys)]));
    expect(EDITOR_KEYS.map(([id, , keys]: string[]) => [id, keys])).toEqual(own.filter(([id, keys]) => labels.has(id) && menus.get(id) !== same(keys)));
  });
});

describe("open and closed", () => {
  const closed = () => {
    const drawn = draw();
    expect(drawn.map(({ component }) => component)).toEqual(["div"]);
    expect(drawn[0].calls).toEqual([{ name: "hidden", args: [] }]);
    expect(mounted(drawn)).toEqual([]);
  };

  test("closed it is one hidden element, and asks the core for nothing", async () => {
    closed();
    expect(sent).toEqual([]);
    await start({}); // before the core has said anything
    closed();
  });

  test("the window's own flag opens it, and closing it takes the flag back", async () => {
    await open();
    expect(shell()).toHaveLength(1);
    await escape();
    expect(now.ui.settings_open).toBe(false);
    expect(changes()).toEqual([]);
    closed();
  });

  test("what is typed as it opens is a search, where there is one", async () => {
    const had = () => view.search.focused;
    for (const [page, more] of [["appearance", 1], ["web", 1], ["library", 0], ["project", 0], ["tools", 0]] as const) {
      const before = had();
      setUi({ settings_open: true, settings_page: page });
      await settle();
      expect([page, view.page, had() - before]).toEqual([page, page, more]);
      setUi({ ide_open: true });
      await settle();
      expect([page, had() - before]).toEqual([page, more]); // once: the keyboard is the user's then
      await escape();
    }
  });

  test("asked for again before the core knows that it closed, it opens again", async () => {
    focus("settings");
    await settle();
    const answer = hold("set_focus");
    await escape();
    focus("");
    focus("shortcuts"); // ⌘/, right after: this comes together with the answer to the closing, and is heard before it
    await settle();
    answer({ told: true });
    await settle();
    expect([shell().length, view.page, view.tab]).toEqual([1, "alerts", 1]);
  });

  test("the core's focus opens it at the setting it points at, and closing it gives the focus back", async () => {
    for (const [target, page, more] of [["web_pair", "web", { tab: 0, sought: "web_pair" }], ["codex_accounts", "harnesses", { harness: "codex" }], ["mods_enabled", "tools", { tab: 4 }], ["project_files", "project", {}], ["", "project", {}]] as const) {
      rig.sent = [];
      focus(target ? `settings:${target}` : "settings");
      expect(focuses()).toEqual([]); // it is there already
      await settle();
      expect([shell().length, view.page]).toEqual([1, page]);
      expect(view).toMatchObject(more);
      await escape();
      expect([focuses(), now.navigation.focus_widget]).toEqual([[""], ""]);
      closed();
    }
  });

  test("it stays while either still has it open, and nothing stays over the window when neither does", async () => {
    await open("instructions");
    setUi({ settings_open: false });
    await settle();
    expect(view.shell.is_open()).toBe(true);
    await press("instructions-global-edit");
    expect(view.dialog.is_open()).toBe(true);
    expect(named("CodeEditor").map((one) => [one.args[0].args[0], last(one, "label")])).toEqual([["markdown", "Instructions"]]);
    focus("");
    await settle();
    expect([view.shell, view.dialog, view.sure].map((overlay) => overlay.is_open())).toEqual([false, false, false]);
    closed();
  });

  test("what is read when it opens is drawn when it comes, though a selector asked for it", async () => {
    view.page = "tools";
    setUi({ settings_open: true });
    expect(sent.map(({ type }) => type)).toEqual(["set_focus", "catalog_list", "adoption_list"]);
    [rig.redrawn, rig.notified] = [0, 0];
    await settle();
    expect(redrawn).toBeGreaterThan(0); // `cx.notify()` would draw nothing here
    expect(named("Button", "prompts-0-open")).toHaveLength(1); // of the catalog
  });

  test("it is open from the start when the store says so", async () => {
    await start({ ...CORE, ui: { settings_open: true } });
    expect(shell()).toHaveLength(1);
    expect([chosen("theme"), view.selects.width.value()]).toEqual([["Standard theme"], ""]);
    view.show("layout", cx);
    expect(view.selects.width.value()).toBe("320");
  });

  test("closed, no change of the store is looked into, wakes it or is subscribed to", async () => {
    const trap = (name: string) => new Proxy({}, { get: (_, key) => { throw new Error(`${name}.${String(key)} was read`); } });
    const wakes = () => {
      [rig.redrawn, rig.sent] = [0, []];
      const before = watches.map(({ value }) => value);
      for (const name of ["settings", "status", "sessions", "atlas", "mods", "jobs"]) update({ [name]: trap(name) });
      update({ sessions: { open: [{ id: 9 }] }, workspaces: { selected: 2, items: [] }, notifications: { items: [] } });
      expect(watches.map((one) => Object.is(one.select(now), one.value))).toEqual(watches.map(() => true));
      expect([redrawn, watches.map(({ value }, i) => Object.is(value, before[i])), sent]).toEqual([0, before.map(() => true), []]);
    };
    expect(watches.length).toBeGreaterThan(6);
    wakes();
    await start();
    await open("tools");
    await escape();
    wakes(); // and so again after it was open
    update({ settings, status: CORE.status, workspaces: CORE.workspaces, atlas: CORE.atlas });
    await open("safety");
    rig.redrawn = 0;
    update({ settings: { ...settings, theme: "warm" } });
    expect(redrawn).toBe(1); // open, it is drawn again
  });

  test("each of the core's widgets for Settings opens its own page", async () => {
    const [, body] = read("../../src/core/commands.odin").match(/settings_focus :: proc\(widget: string\) -> bool \{([^}]*)\}/)!;
    const widgets = [...body.matchAll(/== "(\w+)"/g)].map(([, widget]) => widget);
    widgets.push("shortcuts"); // a sheet of its own to the core, and a part of Settings here
    const PLACES: Record<string, any> = { shortcuts: { page: "alerts" }, settings: { page: "alerts", tab: 1 }, settings_tools: { page: "library", by: "tool" }, settings_crew: { page: "tools", tab: 3 }, settings_mods: { page: "tools", tab: 4 }, settings_instructions: { page: "instructions" } };
    expect(widgets.sort()).toEqual(Object.keys(PLACES).sort());
    for (const widget of widgets) {
      Object.assign(view, { page: widget === "shortcuts" ? "tools" : "alerts", tab: 1 });
      rig.sent = [];
      focus(widget);
      await settle();
      // (the core gathers what the other pages show only for a focus on Settings itself)
      expect([widget, view.shell.is_open(), focuses()]).toEqual([widget, true, widget === "shortcuts" ? ["settings"] : []]);
      expect({ page: view.page, tab: view.tab, by: view.by }).toMatchObject(PLACES[widget]);
      await escape();
      expect([widget, focuses().at(-1), now.navigation.focus_widget]).toEqual([widget, "", ""]);
      closed();
    }
    // from one to the other while it is open — must invalidate the GPUI view
    focus("settings_crew");
    const before = redrawn;
    focus("settings_mods");
    expect([view.tab, redrawn > before]).toEqual([4, true]);
  });

  test("moving focus elsewhere while set_focus('settings') is in flight does not clobber the new focus", async () => {
    const release = hold("set_focus");
    rig.sent = [];
    setUi({ settings_open: true });
    expect(focuses()).toEqual(["settings"]);
    // external focus moves to palette before set_focus("settings") resolves
    focus("palette");
    await settle();
    expect(focuses()).toEqual(["settings"]); // never sent set_focus("") over "palette"
    await release({ ok: true });
  });

  test("the window's own flag has the core look at Settings too, which is when it gathers the lists", async () => {
    setUi({ settings_open: true });
    await settle();
    expect([focuses(), now.navigation.focus_widget]).toEqual([["settings"], "settings"]);
    await escape();
    expect([focuses(), now.navigation.focus_widget]).toEqual([["settings", ""], ""]);
    // closed before the core has answered: it does not come back, and the core is not left there
    rig.sent = [];
    setUi({ settings_open: true });
    draw();
    view.shell.close();
    await settle();
    expect([focuses(), now.navigation.focus_widget, view.shell.is_open()]).toEqual([["settings", ""], "", false]);
    closed();
    // and opened again before the core knows it was closed
    await open();
    rig.sent = [];
    view.shell.close();
    await Promise.resolve();
    await Promise.resolve();
    setUi({ settings_open: true });
    await settle();
    expect([focuses(), now.navigation.focus_widget, view.shell.is_open()]).toEqual([["", "settings"], "settings", true]);
  });

  test("it goes when the window goes elsewhere, and asks nothing over that", async () => {
    const navigation = (more: any) => () => update({ navigation: { ...now.navigation, ...more } });
    const WAYS: [string, () => void, string[]][] = [
      ["notifications", () => focus("notifications"), []],
      ["Atlas", () => focus("atlas:chat"), []],
      ["nothing", () => focus(""), []],
      ["jobs", navigation({ left_tab: "all_jobs" }), [""]],
      ["mods", navigation({ left_tab: "mods" }), [""]],
      ["home", navigation({ home_open: true }), [""]],
      ["palette", () => setUi({ palette_open: true }), [""]],
    ];
    for (const [name, go, released] of WAYS) {
      for (const typed of ["nothing", "a form", "a row"]) {
        await start();
        await open(typed === "a form" ? "sessions" : "web");
        if (typed === "a form") {
          await press("open-app-go");
          field("name").set_value("docs");
          expect(view.dialog.dirty).toBe(true);
        }
        if (typed === "a row") {
          view.edits.web_listen.edit();
          view.edits.web_listen.type("1.2.3.4:5");
        }
        go();
        await settle();
        expect([name, typed, view.shell.is_open(), view.dialog.is_open(), question, layers, now.ui.settings_open]).toEqual([name, typed, false, false, null, [], false]);
        expect([name, focuses()]).toEqual([name, released]); // what has the focus now keeps it
        closed();
      }
    }
    // a change that goes nowhere leaves it
    await start();
    await open("web");
    update({ navigation: { ...now.navigation, left_open: false }, sessions: { open: [] } });
    await settle();
    expect(view.shell.is_open()).toBe(true);
  });

  test("what the window opened over it stays, whatever is typed under that", async () => {
    for (const typed of ["nothing", "a form", "a form that is asked about", "a row"]) {
      await start();
      await open(typed.startsWith("a form") ? "sessions" : "web");
      if (typed.startsWith("a form")) {
        await press("open-app-go");
        field("name").set_value("docs");
      }
      if (typed === "a form that is asked about") view.dialog.close();
      if (typed === "a row") {
        view.edits.web_listen.edit();
        view.edits.web_listen.type("1.2.3.4:5");
      }
      const under = { nothing: [view.shell], "a row": [view.shell, view.edits.web_listen] }[typed] ?? [view.shell, view.dialog];
      const palette = state("OverlayState", ["modal"]);
      const asked = question;
      palette.open();
      rig.question = asked; // the worst of it: still asked when Settings goes
      expect([typed, layers.map(({ owner }) => under.indexOf(owner))]).toEqual([typed, [...under.keys(), -1]]);
      setUi({ palette_open: true });
      await settle();
      expect([typed, layers.length, layers[0]?.owner === palette, palette.is_open(), question]).toEqual([typed, 1, true, true, null]);
      expect([typed, view.shell.is_open(), view.dialog.is_open(), now.ui.settings_open]).toEqual([typed, false, false, false]);
      closed();
    }
  });

  test("closed while the agents are looked for again, it does not take the focus back", async () => {
    const WAYS: [string, () => any, string[], string][] = [
      ["another place", () => focus("notifications"), [], "notifications"],
      ["Escape", escape, [""], ""],
      ["nothing", () => {}, ["settings"], "settings"],
    ];
    for (const [name, go, asked, at] of WAYS) {
      await start();
      await open("harnesses/pi");
      const found = hold("rescan");
      await press("pi-again");
      await go();
      await settle();
      await found();
      expect([name, focuses(), now.navigation.focus_widget, view.shell.is_open()]).toEqual([name, asked, at, name === "nothing"]);
    }
  });

  test("the palette is opened from it after it has closed", async () => {
    await open("alerts/Keyboard shortcuts");
    last(named("Button", "shortcuts-open")[0], "on_click")({}, cx);
    expect([ran, focuses(), now.ui.settings_open]).toEqual([["palette"], [""], false]); // the focus is given back before the palette takes it
    await settle();
    expect([view.shell.is_open(), focuses()]).toEqual([false, [""]]);
  });
});

describe("the pages", () => {
  beforeEach(() => open());

  /** What is in the list on the left: its rows, by the words a screen reader has for them. */
  const rail = () => named("ListDetailShell")[0].calls.filter(({ name }) => name === "row").flatMap(({ args }) => all(args[0]));
  const rows = () => rail().filter((one) => one.component === "Row" && last(one, "on_click")).map((one) => [last(one, "label"), last(one, "selected"), one]);
  const click = async (label: string) => {
    const row = rows().find(([own]) => own === label);
    if (!row) throw new Error(`${label} is not in ${rows().map(([own]) => own)}`);
    last(row[2], "on_click")({}, cx);
    await settle();
  };
  const marked = () => named("Row").filter((one) => last(one, "label") === "The setting you looked for");

  test("are in groups, in one list", async () => {
    expect(rail().filter(({ component }) => component === "Text").map(({ args }) => args[0]).filter((text) => /^[A-Z]+$/.test(text))).toEqual(["WORKSPACE", "AGENTS", "SYSTEM"]);
    expect(rows().map(([label]) => label)).toEqual([
      "Appearance", "Inspector & Layout", "Sessions & Files", "Editor", "Notifications, Keys & Updates", "Harnesses", "Instructions", "Tool Library", "Atlas & Jobs", "Safety & Agent Access", "Web & Machines",
    ]);
    await click("Safety & Agent Access");
    expect([view.page, rows().filter(([, selected]) => selected).map(([label]) => label)]).toEqual(["safety", ["Safety & Agent Access"]]);
    expect(rail().filter(({ component }) => component === "Badge").map(({ args }) => args[0])).toEqual(["1", "1"]); // a setup rule and an update wait
  });

  test("each says something, before the core has and after", async () => {
    const titles = () => named("SettingsGroup").map((one) => one.args[0]);
    for (const [name, show] of SCENES) {
      show();
      view.refresh();
      await settle();
      expect([name, titles().length > 0]).toEqual([name, true]);
    }

    await start({ ui: { settings_open: true } });
    for (const [name, show] of SCENES) {
      show();
      expect([name, titles().length + named("EmptyState").length > 0]).toEqual([name, true]);
    }
  });

  test("every switch of the core's registry is on one of them, once, but for what it moves back itself", () => {
    const seen = SCENES.flatMap(([, show]) => (show(), ids()));
    for (const { id } of REGISTRY.filter(({ kind }) => kind === "Switch")) expect([id, seen.filter((one) => one === `${id}-switch`).length]).toEqual([id, RETIRED.includes(id) ? 0 : 1]);
    expect(RETIRED).toEqual(["separate_core"]);
  });

  test("a search finds settings, not only pages, and a click goes to one and marks it", async () => {
    view.search.set_value("daily spend");
    expect(rows()).toEqual([]);
    view.search.set_value("limits");
    await click("Global job limits, in Atlas & Jobs › Jobs");
    expect([view.page, view.tab, view.sought, marked().length]).toEqual(["atlas", 2, "job_limits", 1]);
    expect(named("SettingsGroup")[0].args[0]).toBe("Cost and budget"); // its cards are first: a page cannot be scrolled from here
    last(marked()[0], "on_click")({}, cx);
    expect(marked()).toEqual([]);
    // a tab is found, and by other words than a label's
    view.search.set_value("undo history");
    await click("Undo history");
    expect([view.page, view.tab, view.sought]).toEqual(["safety", 3, ""]);
    view.search.set_value("reasoning effort codex");
    await click("Default model for Codex, in Harnesses › Codex");
    expect([view.page, view.harness, marked().length]).toEqual(["harnesses", "codex", 1]);
    // the core's own hints and keywords count too
    update({ settings: { ...settings, items: settings.items.map((item) => (item.id === "tidy_projects" ? { ...item, keywords: "declutter" } : item)) } });
    view.search.set_value("declutter");
    expect(rows()).toHaveLength(1);
  });

  test("all that is found is there to be marked, whatever the core has", async () => {
    const CORES: [string, any][] = [
      ["all", CORE],
      ["nothing yet", { settings: { items: settings.items } }],
      ["another machine's", { ...CORE, settings: { ...settings, can_manage_tools: false, machines: { enabled: false, items: [] }, web: { enabled: false, devices: [] } } }],
    ];
    for (const [name, core] of CORES) {
      await start({ ...core, ui: { settings_open: true } });
      for (const one of index(now.settings.items).filter(({ id }: any) => id)) {
        view.go(cx, one);
        await settle();
        const absent = name === "nothing yet" && (one.place.startsWith("harnesses.") || one.place === "project" || one.id === "sound-finished" || one.id === "notify_grid" || one.id === "confirm_close" || one.id === "confirm_policy");
        if (!absent) expect([name, one.id, marked().length]).toEqual([name, one.id, 1]);
      }
    }
    expect(index(settings.items).some(({ id }: any) => RETIRED.includes(id))).toBe(false);
  });

  test("the button goes back to what is on screen, by its name", async () => {
    const label = () => last(named("Button", "settings-return")[0], "label");
    expect(label()).toBe("Return to Fix the build");
    update({ sessions: { current: 9, open: [{ id: 9, title: "A title that is far too long for a button to have", project: 1 }] } });
    expect(label()).toBe("Return to A title that is far too lon…");
    update({ sessions: { current: 0, open: [] } });
    expect(label()).toBe("Return to One"); // the project's
    update({ tools: { ...CORE.tools, project: null } });
    expect(label()).toBeUndefined(); // the × is there still
    for (const [component, id] of [["Button", "settings-return"], ["IconButton", "settings-close"]]) {
      await start();
      await open("alerts");
      view.search.set_value("pairing");
      last(named(component, id)[0], "on_click")({}, cx);
      await settle();
      expect([id, view.shell.is_open(), view.page, now.ui.settings_open]).toEqual([id, false, "alerts", false]);
    }
  });

  test("it is made as the other dialogs are: from edge to edge, with no footer", async () => {
    const [modal] = shell();
    const calls = modal.calls.map(({ name }) => name);
    expect([calls.includes("frameless"), last(modal, "width"), calls.filter((name) => /^(submit_label|on_submit|footer_action|description)$/.test(name))]).toEqual([true, WIDTHS.settings, []]);
    expect(named("ListDetailShell")[0].args.slice(0, 2)).toEqual(["settings", ""]);
  });

  test("every icon is in the window", () => {
    const drawn = SCENES.flatMap(([, show]) => DETAILS.flatMap((detail) => (show(), view.set(cx, detail), draw())));
    const icons = new Set(drawn.flatMap((one) => (one.component === "Icon" ? [one.args[0]] : one.component === "IconButton" ? [one.args[1]] : one.calls.filter(({ name }) => name === "icon").map(({ args }) => args[0]))));
    expect(icons.size).toBeGreaterThan(20);
    expect([...icons].filter((icon) => !ICONS.has(icon))).toEqual([]);
  });

  test("every page draws where nothing is yet: no project, no session, no agent but those looked for", async () => {
    await start({ ...CORE, workspaces: { selected: 0, items: [], recent_folders: [] }, sessions: { ...CORE.sessions, open: [], current: 0 } });
    await open();
    for (const [name, show] of SCENES) {
      show();
      await settle();
      expect([name, draw().length > 0]).toEqual([name, true]);
    }
  });

  test("ids are said once, and a state is drawn in one place, on every page and in every form", async () => {
    const check = (where: string) => {
      const [said, states] = [ids(), mounted(draw())];
      expect([where, said.filter((id, i) => said.indexOf(id) !== i)]).toEqual([where, []]);
      expect([where, states.filter((one, i) => states.indexOf(one) !== i).map(({ kind, args }) => [kind, ...args])]).toEqual([where, []]);
    };
    for (const [name, show] of SCENES) {
      for (const detail of DETAILS) {
        show();
        view.set(cx, detail);
        check(name);
      }
    }
    // there and back again: the same states, not new ones
    const states = () => mounted(draw());
    at("atlas", "Jobs")();
    const first = states();
    at("appearance")();
    expect(states().length).not.toBe(first.length);
    at("atlas", "Jobs")();
    expect(states().every((one, i) => one === first[i])).toBe(true);
    view.set(cx, { page: "harnesses", harness: "agy", unfolded: "" });
    await press("agy-account-add");
    check("a form over a page");
  });

  test("the search takes Enter to the first thing it finds, and stays with nothing to find", async () => {
    const enter = async () => (view.search.fire("submit"), await settle());
    // a label is found by its letters in order, as the list finds it, and the words as they are
    for (const [query, page] of [["pair", "web"], ["harnss", "harnesses"], ["job limits", "atlas"], ["zzzq", "atlas"]]) {
      view.search.set_value(query);
      await enter();
      expect([query, view.page, view.search.value(), view.shell.is_open()]).toEqual([query, page, "", true]);
    }
  });
});

describe("an answer that comes late", () => {
  const gone = () => {
    expect([view.shell.is_open(), view.dialog.is_open(), layers, view.form, view.pairing]).toEqual([false, false, [], null, null]);
    expect(draw().map(({ component }) => component)).toEqual(["div"]);
  };
  /** Everything that reads before it opens a form, and what it reads. */
  const FORMS: [string, any, string][] = [
    ["instructions", {}, "instructions-pi-edit"], ["tools", { unfolded: "skill-0" }, "skill-0-edit"], ["tools", { unfolded: "skill-0" }, "skill-0-share"],
    ["tools", { unfolded: "skill-3" }, "skill-3-adopt"], ["tools", {}, "skills-adopt-all"], ["tools", { tab: 3, unfolded: "profile-0" }, "profile-0-edit"],
  ];

  test("opens no form over a window that has closed Settings, or has opened it anew", async () => {
    for (const [page, more, id] of FORMS) {
      for (const again of [false, true]) {
        await start();
        await open(page);
        view.set(cx, more);
        const type = await (async () => {
          await press(id);
          const { type } = changes()[0];
          expect([id, view.dialog.is_open()]).toEqual([id, true]); // when nobody closes it
          view.dialog.commit();
          await settle();
          return type;
        })();
        const answer = hold(type);
        await press(id);
        await escape();
        if (again) await open(page);
        await answer();
        if (again) expect([id, view.dialog.is_open(), view.form]).toEqual([id, false, null]);
        else gone();
      }
    }
    await start();
    view.ask(cx, { title: "Any", submit: "Go", fields: [], run: () => [] });
    gone();
  });

  test("leaves no pairing code behind", async () => {
    await open("web");
    for (const again of [false, true]) {
      const answer = hold("web_pair");
      await press("web-pair-go");
      await escape();
      if (again) await open("web");
      await answer();
      if (!again) gone();
      expect(view.pairing).toBeNull();
      await open("web");
      expect(named("Text", "ABC-123")).toEqual([]);
    }
  });

  test("does not replace a newer form", async () => {
    await open("tools");
    view.set(cx, { unfolded: "skill-0" });
    const [first, second] = [hold("skill_list"), hold("skill_list")];
    await press("skill-0-edit");
    await press("skill-0-share");
    await second();
    expect(view.form.title).toBe("Who gets review");
    field("every").set_value("some");
    field("harnesses").set_value("pi");
    await first();
    expect([view.form.title, field("harnesses").value()]).toEqual(["Who gets review", "pi"]);
    // nor one that needed nothing read, nor comes after that was closed
    for (const close of [false, true]) {
      await start();
      await open("tools");
      view.set(cx, { unfolded: "skill-0" });
      const late = hold("skill_list");
      for (const id of close ? ["skill-add", "skill-0-edit"] : ["skill-0-edit", "skill-add"]) await press(id);
      if (close) (view.dialog.close(), await settle());
      await late();
      expect(view.form?.title).toBe(close ? undefined : "New skill");
    }
  });

  test("does not replace what was read after it", async () => {
    const list = (id: string) => ({ ...REPLIES.catalog_list, tools: [tool(id, "extensions")] });
    const shown = () => view.catalog.tools.map(({ name }: any) => name);
    await open("tools");
    const [first, second] = [hold("catalog_list"), hold("catalog_list")];
    view.refresh();
    view.refresh();
    await second(list("new"));
    await first(list("old"));
    expect(shown()).toEqual(["new"]);
    // nor what was read when it was open before
    const before = hold("catalog_list");
    view.refresh();
    await escape();
    [rig.redrawn, rig.sent] = [0, []];
    await before(list("before"));
    expect([shown(), redrawn]).toEqual([["new"], 0]);
    for (const [page, type, keeps] of [["tools", "adoption_list", "backups"], ["safety", "grant_list", "access"]]) {
      await open(page);
      const [first, second] = [hold(type), hold(type)];
      view.refresh();
      view.refresh();
      await second({ mark: 2 });
      await first({ mark: 1 });
      expect([type, view[keeps]]).toEqual([type, { mark: 2 }]);
    }
  });

  test("does not replace the plan of the agent that was asked for after it, nor bring one back", async () => {
    const plan = (text: string) => ({ plans: [{ layers: [], conflicts: [], managed_text: text }] });
    await open("instructions");
    const [first, second, third] = [hold("instruction_plan"), hold("instruction_plan"), hold("instruction_plan")];
    await press("instructions-pi-plan");
    await press("instructions-claude-plan");
    await second(plan("claude's"));
    await first(plan("pi's"));
    expect([view.planned.harness, view.planned.plan.managed_text]).toEqual(["claude", "claude's"]);
    await press("instructions-pi-plan");
    await press("instructions-claude-hide");
    await third(plan("pi's"));
    expect(view.planned).toBeNull();
    const last = hold("instruction_plan");
    await press("instructions-pi-plan");
    await escape();
    await last(plan("pi's"));
    expect(view.planned).toBeNull();
  });

  test("what the pages show is read once, also when the core points elsewhere at once", async () => {
    const reads = () => sent.filter(({ type }) => type === "catalog_list").length;
    focus("settings:skills");
    await settle();
    expect(reads()).toBe(1);
    await escape();
    rig.sent = [];
    view.page = "tools";
    setUi({ settings_open: true }); // the core then says it has its focus there
    await settle();
    expect([reads(), focuses()]).toEqual([1, ["settings"]]);
  });

  test("a refusal is still said, and the control is as it was when it opens again", async () => {
    await open("atlas/Memory");
    const answer = hold("set_memory_fts_retention");
    view.selects.retention.set_value("0");
    await select("retention", "0");
    await escape();
    await answer({ ok: false, error: "Not now" });
    expect(toasts).toEqual([["Not now", "danger"]]);
    await open();
    expect(view.selects.retention.value()).toBe("90");
  });
});

describe("the forms", () => {
  beforeEach(() => open("sessions"));
  const submit = () => named("FormModal", view.dialog)[0];

  test("ask before what was typed is lost, and cannot be sent half filled", async () => {
    await press("open-app-go");
    expect([view.dialog.dirty, last(submit(), "submit_disabled")]).toEqual([false, true]);
    field("name").set_value("docs");
    expect([view.dialog.dirty, last(submit(), "submit_disabled")]).toEqual([true, false]);
    field("name").set_value("");
    expect(view.dialog.dirty).toBe(false);
    last(submit(), "on_submit")(cx);
    await settle();
    expect(changes()).toEqual([]);
  });

  test("stay open with the reason when the core refuses, and close when it does not", async () => {
    await press("open-app-go");
    replies.new_app_tab = { ok: false, error: "Already added" };
    await fill({ name: "docs" });
    expect(view.dialog.is_open()).toBe(true);
    expect(named("Text", "Already added")).toHaveLength(1);
    delete replies.new_app_tab;
    last(submit(), "on_submit")(cx);
    last(submit(), "on_submit")(cx); // once is enough
    await settle();
    expect(view.dialog.is_open()).toBe(false);
    expect(changes()).toHaveLength(2);
  });
});

/** What only Deckhand's own prompt sends (`refusal` in `window/src/host.rs`). */
const NEVER = [...read("../src/host.rs").match(/if matches!\(\s*kind,([^)]+)\)/s)![1].matchAll(/"(\w+)"/g)].map(([, type]) => type);
/** Commands of the core that `schema/released-v1.json` has not yet: out of here, and of the panel's cast, when it does. */
const UNRELEASED = new Map<string, Map<string, boolean>>();
/** The window's own, which the core never hears of (`window/src/editor_file.rs`). */
const OWN = new Map([["set_editor", new Map(Object.keys(CORE.ui.editor).filter((key) => key !== "problem" && key !== "path").map((key) => [key, false]))]]);
/** Arguments the core takes and its list of commands leaves out (`command_harness` in `src/core/harness.odin`). */
const UNLISTED: Record<string, string[]> = { new_claude_session: ["harness"] };

test("what the panel sends that has no type yet is the core's, and approving a mod is not in it", () => {
  expect(NEVER).toEqual(expect.arrayContaining(["mod_approve", "mod_propose"]));
  for (const file of FILES) for (const type of NEVER) expect([file, readFileSync(`${PANEL}/${file}`, "utf8").includes(type)]).toEqual([file, false]);
  for (const [type, args] of UNRELEASED) {
    expect(read("../../src/core/command_table.odin")).toContain(`{type = "${type}", args = "${[...args.keys()].join(", ")}"`);
    expect([type, COMMANDS.has(type)]).toEqual([type, false]);
  }
  expect(read("../../src/core/harness.odin")).toMatch(/case New_Claude_Session: +return c\.harness, true/);
  for (const [type, args] of Object.entries(UNLISTED)) for (const arg of args) expect([type, arg, COMMANDS.get(type)!.has(arg)]).toEqual([type, arg, false]); // or it goes from here
});

test("whatever is pressed, on any page, is a command the core has, with its arguments", async () => {
  const types = new Set<string>();
  const check = () => {
    for (const { type, ...args } of sent) {
      types.add(type);
      expect(NEVER).not.toContain(type);
      const known = COMMANDS.get(type) ?? OWN.get(type) ?? UNRELEASED.get(type);
      expect([type, Boolean(known)]).toEqual([type, true]);
      expect([type, Object.keys(args).filter((arg) => !known!.has(arg) && !UNLISTED[type]?.includes(arg)), [...known!].filter(([arg, needed]) => needed && args[arg] === undefined).map(([arg]) => arg)]).toEqual([type, [], []]);
      expect([type, "confirm" in args, "confirm_token" in args]).toEqual([type, false, false]); // the window's own to send
    }
    for (const id of ran) expect([id, ACTIONS.has(id)]).toEqual([id, true]);
    [rig.sent, rig.ran] = [[], []];
  };
  const given: Record<string, (one: Drawn) => any[]> = { on_click: () => [{}, cx], on_change: (one) => [one.component === "Select" ? "1" : true, cx], on_select: () => [1, cx], on_save: () => ["5", cx], on_confirm: () => [cx], on_submit: () => [cx] };

  // what can be pressed, each with a name: what it is, what it says, and which of those that are and say the same
  const handlers = () => {
    const seen = new Map<string, number>();
    const drawn = draw();
    const list = new Set(drawn.find((one) => one.component === "ListDetailShell")!.calls.filter(({ name }) => name === "row").flatMap(({ args }) => all(args[0])));
    return drawn.filter((one) => !last(one, "disabled")).flatMap((one) => one.calls.filter(({ name }) => given[name]).map(({ name, args }) => {
      const what = JSON.stringify([one.component, name, one.args.filter((arg) => typeof arg === "string"), last(one, "label"), last(one, "title")]);
      seen.set(what, (seen.get(what) ?? 0) + 1);
      return { one, name, does: args[0], listed: list.has(one), key: `${what} ${seen.get(what)}` };
    }));
  };
  for (const scope of ["0", "1", "2"]) { // the second project has a setup
    const gone = new Set<string>(); // the pages of the list, which are gone to from every page for the first project, and once for each other
    for (const [, show] of SCENES) {
      const reset = async (detail: any) => {
        await start();
        await open();
        view.scope.set_value(scope);
        view.grantee.set_value("1");
        show();
        view.refresh();
        await settle();
        view.set(cx, { verified: REPLIES.skill_verify, ...detail });
        rig.sent = [];
      };
      await reset({});
      const plain = handlers();
      const known = new Set(plain.map(({ key }) => key));
      // a detail is pressed for what it brings: the rest of its page is pressed without it
      const pressed = DETAILS.flatMap((detail: any) => {
        if (Object.keys(detail).length === 0) return plain.flatMap(({ key, listed }, i) => (listed && scope !== "0" && gone.size === gone.add(key).size ? [] : [[detail, i]]));
        const was = Object.fromEntries(Object.keys(detail).map((key) => [key, view[key]]));
        view.set(cx, detail);
        const brought = handlers().flatMap(({ key }, i) => (known.has(key) ? [] : [[detail, i]]));
        view.set(cx, was);
        return brought;
      });
      for (const [detail, i] of pressed) {
        await reset(detail);
        const { one, name, does } = handlers()[i];
        expect([one.component, one.args[0], name, typeof does(...given[name](one))?.then]).toEqual([one.component, one.args[0], name, "undefined"]); // the runtime takes no promise from a callback
        await settle();
        if (view.sure.is_open()) await sure();
        if (view.form) {
          for (const { key, optional, state } of view.form.fields) if (!optional && !state.value()) state.set_value(({ port: "80", dir: "/x" } as any)[key] ?? "x");
          const spare = view.form.fields.find(({ state, kind }: any) => kind === "text" && !state.value());
          if (view.missing()) spare?.state.set_value("x");
          expect([view.form.title, view.missing()]).toEqual([view.form.title, ""]);
          last(named("FormModal", view.dialog)[0], "on_submit")(cx);
        }
        await settle();
        check();
      }
    }
  }
  // each of these is somewhere to be pressed
  for (const type of [
    "set_theme", "set_appearance", "set_text_size", "set_terminal_text_size", "set_reduce_motion", "set_dim_panes", "set_layout", "open_workspace", "set_home_dir", "set_folder", "setup_sheet", "set_keep_sessions", "set_tidy_projects",
    "set_pi_path", "set_harness_model", "set_harness_flags", "set_claude_default_flags", "set_claude_usage", "set_project_harness", "reset_project_harnesses", "add_claude_account", "rename_claude_account", "set_claude_account_default", "remove_claude_account",
    "add_antigravity_account", "rename_antigravity_account", "set_antigravity_account_default", "remove_antigravity_account", "install_agy", "harness_overlay_set", "harness_overlay_approve", "harness_overlay_remove", "instructions_set", "set_agent_name", "set_agent_model",
    "catalog_set_activations", "catalog_set_policy", "skill_write", "skill_set_scope", "skill_graduate", "skill_trust_assets", "skill_verify", "skill_remove", "skill_purge", "skill_adopt", "skills_adopt_all", "skills_trust_all", "setup_template_save", "setup_template_apply", "setup_template_sync", "setup_template_unlink", "instruction_plan", "instructions_adopt", "adoption_restore", "adoption_purge", "prompt_create", "set_pi_extension",
    "subagent_profile_create", "subagent_profile_set", "subagent_profile_clone", "subagent_profile_archive", "subagent_profile_purge", "subagent_adopt", "subagents_adopt_all", "set_mods_enabled", "set_mods_paused", "mod_disable", "mod_revert", "mod_reload", "mod_check", "restart_without_mods",
    "set_permission_level", "set_safety_dial", "set_confirm_policy", "set_close_confirm", "set_job_limits", "jobs_pause", "set_memory_fts_retention", "set_project_memory_link", "set_atlas_learns", "set_prompt_recall", "grant_create", "grant_narrow", "grant_pause", "grant_resume", "grant_revoke", "grant_undo_group", "ledger_undo", "copy_control_token",
    "set_web_access", "set_web_listen", "web_pair", "web_revoke", "set_remote_machines", "set_machines_reachable",
    "new_claude_session", "new_chat", "open_file", "create_file", "reveal_in_finder", "copy_control_token", "set_notifications", "set_notify", "update_check", "update_download", "update_later", "update_skip", "set_update_check",
  ])
    expect([type, types.has(type)]).toEqual([type, true]);
}, 240_000); // (five seconds of work: a minute was not enough on a Mac with a load of 200)

describe("what is worked out", () => {
  test("a harness's state and its steps", () => {
    const of = (more: any) => harnessState(harness("pi", more))[1];
    expect([of({}), of({ pending: true, installed: false }), of({ installed: false, state: "missing" }), of({ state: "too_old" }), of({ signed_out: true }), of({ state: "error" })]).toEqual(["Installed", "Checking…", "Not installed", "Update needed", "Signed out", "Not loaded"]);
    const done = (more: any) => steps("claude", harness("claude", more)).map((step: any) => step.done);
    expect([done({}), done({ installed: false }), done({ signed_out: true }), done({ update_available: true })]).toEqual([[true, true, true], [false, false, false], [true, true, false], [true, false, true]]);
    const update = (more: any) => steps("pi", harness("pi", { update_available: true, ...more }))[1];
    expect(update({ update_command: "nix profile upgrade pi", update_note: "Installed with nix: update it there" })).toMatchObject({ command: "nix profile upgrade pi", text: "Update it: this version is too old for Deckhand · Installed with nix: update it there" });
    // a released core says neither: as it was
    expect(update({})).toEqual({ id: "version", done: false, text: "Update it: this version is too old for Deckhand", command: steps("pi", harness("pi", { installed: false }))[0].command });
  });

  test("a limit is a number the core takes", () => {
    expect(readLimit("max_cost", "0.5")).toEqual([0.5, ""]);
    expect(readLimit("stall", " 1 ")).toEqual([1, ""]);
    for (const [id, text] of [["stall", "0"], ["max_turns", "1.5"], ["day", "-1"], ["day", ""], ["day", "x"], ["day", "Infinity"], ["max_turns", "1e10"]]) expect([id, text, readLimit(id, text)[0]]).toEqual([id, text, null]);
  });

  test("the terminal's text stays within 9 to 28 points, below which is the theme's own", () => {
    for (let pt = 0, i = 0; i < 40; i++) expect((pt = stepText(pt, 1)) >= 9 && pt <= 28).toBe(true);
    expect([stepText(9, -1), stepText(28, 1), stepText(14, -1)]).toEqual([0, 28, 13]);
  });

  test("every setting of the core has a place, and only a page or a setting is one", () => {
    for (const { id } of REGISTRY) expect([id, PAGES.some(([page]: string[]) => page === placeFor(id)?.page)]).toEqual([id, true]);
    expect([placeFor("web"), placeFor("codex_accounts"), placeFor("job_limits"), placeFor("nothing"), placeFor("")]).toEqual([{ page: "web", tab: undefined }, { page: "harnesses", tab: "codex" }, { page: "atlas", tab: 2 }, undefined, undefined]);
    for (const [id, place] of MORE) expect([id, PAGES.some(([page]: string[]) => page === place.split(".")[0])]).toEqual([id, true]);
    expect(new Set(MORE.map(([id]: string[]) => id)).size).toBe(MORE.length);
  });

  test("a search has the exact name first, and letters in their order only when no words match", () => {
    const all = index(settings.items);
    const labels = (query: string) => search(all, query).map(({ label }: any) => label);
    expect(labels("kit gallery")[0]).toBe("Kit Gallery");
    expect(labels("appearance")[0]).toBe("Appearance");
    expect(labels("kt gllry")).toEqual(["Kit Gallery"]);
    expect([labels("  "), labels("zzzq")]).toEqual([[], []]);
    expect(labels("a").length).toBeLessThanOrEqual(40);
  });

  test("settings_pending clears on ack and clicking an Atlas notification preserves its new inbox focus", async () => {
    await start({ ...CORE, navigation: { focus_widget: "atlas", focus_target: "" } });
    setUi({ settings_open: true, settings_pending: true });
    update({ navigation: { focus_widget: "settings", focus_target: "" } });
    await settle();
    expect(now.ui.settings_pending).toBeFalsy();
    // Now an Atlas notification navigates to atlas:inbox
    rig.sent = [];
    update({ navigation: { focus_widget: "atlas", focus_target: "inbox" } });
    await settle();
    expect([view.shell.is_open(), sent]).toEqual([false, []]);
  });

  test("a refused edit resets after switching away and back to its page", async () => {
    await open("atlas");
    view.turn(cx, { tab: 2 });
    const refuse = hold("set_pi_path");
    const save = last(named("InlineEditRow").find((el) => el.args[0] === view.edits.pi_path)!, "on_save");
    view.edits.pi_path.set_value("relative/pi");
    save("relative/pi", cx);
    view.show("appearance", cx);
    await refuse({ ok: false, error: "must be absolute" });
    view.show("atlas", cx);
    expect(view.edits.pi_path.value()).toBe(settings.pi_path);
  });

  test("early Escape on Settings opened over Atlas cancels in-flight set_focus and ignores late echo", async () => {
    await start({ ...CORE, navigation: { focus_widget: "atlas", focus_target: "" } });
    const finishOpen = hold("set_focus");
    const finishClose = hold("set_focus");
    setUi({ settings_open: true, settings_pending: true });
    draw();
    expect(view.shell.is_open()).toBe(true);
    // Close before core echoes focus_widget: "settings"
    view.shell.dismiss();
    view.closed();
    await settle();
    expect(sent.at(-1)).toEqual({ type: "set_focus", widget: "" });
    expect(view.shell.is_open()).toBe(false);
    // Late echo of "settings" must not reopen Settings
    update({ navigation: { focus_widget: "settings", focus_target: "" } });
    expect(view.shell.is_open()).toBe(false);
    await finishOpen({ ok: true });
    update({ navigation: { focus_widget: "", focus_target: "" } });
    await finishClose({ ok: true });
    expect(view.shell.is_open()).toBe(false);
  });
});
