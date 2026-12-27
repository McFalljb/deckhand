// Settings on the new core: its frame, its search, its switches, its forms and what comes late. (What draws them:
// settings_core.ts.)
import { beforeEach, describe, expect, test } from "bun:test";
import { readFileSync, readdirSync } from "node:fs";
import type { SettingRef } from "../../../schema/v2/protocol.gen.js";
import { lint } from "../../../scripts/check-ui-kit.mjs";
import { all, last, ROOT } from "./load";
import { changes, control, core, cx, draw, EDITOR_KEYS, escape, field, fill, flip, focus, focuses, LATER, layers, model, named, old, open, press, put, question, ran, redrawn, refuse, SEEN, sent, setting, settle, setUi, shell, SHORTCUTS, show, start, state, store, sure, SWITCHES, toasts, view, WIDTHS } from "./settings_core";
const { described, index, lacking, MORE, PAGES, placeFor, search, SHOWN, stepText } = model;
const PANEL = `${ROOT}panels/settings`;
const FILES = readdirSync(PANEL).filter((name) => name.endsWith(".js"));
const read = (path: string) => readFileSync(`${ROOT}${path}`, "utf8");
/** Before the core has said anything. */
const NOTHING = Object.fromEntries(Object.keys(SEEN).map((name) => [name, undefined]));
/** Any form, of a page that is on the new core. */
const FORM = { title: "Any", submit: "Go", fields: [{ key: "address", label: "Address" }], run: ({ address }: { address: string }) => ({ type: "web.set_listen", at: { address } }) };
beforeEach(() => start());

describe("the panel's files", () => {
  test("the manifest puts it over the window", () => {
    expect(JSON.parse(readFileSync(`${PANEL}/panel.json`, "utf8"))).toEqual({ slot: "overlays", order: 30 });
    expect(JSON.stringify(JSON.parse(read("layouts/main.json")).layers)).toContain('"overlays"');
  });

  test("every script keeps to the kit, with no exception", () => {
    expect(FILES).toContain("main.js");
    for (const file of FILES) {
      const source = readFileSync(`${PANEL}/${file}`, "utf8");
      expect([file, lint(source, file)]).toEqual([file, []]);
      expect(source).not.toContain("kit-lint-allow");
      for (const [, module] of source.matchAll(/from "([^"]+)"/g)) expect(["deckhand", "deckhand-ui", "gpui-kit", "../../lib/store.js", "../../lib/words.js", "../modals/chrome.js", "../modals/folder.js", ...FILES.map((name) => `./${name}`)]).toContain(module);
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
  };
  const at = () => store.getState().views.navigation?.focus ?? "";
  /** The core points there, and it is drawn. */
  const points = async (widget: string) => (focus(widget), await settle());

  test("closed it is one hidden element, and asks the core for nothing", async () => {
    closed();
    expect([sent, old]).toEqual([[], []]);
    await start(NOTHING); // before the core has said anything
    closed();
  });

  test("the window's own flag opens it, and closing it takes the flag back", async () => {
    await open();
    expect(shell()).toHaveLength(1);
    await escape();
    expect([store.getState().ui.settings_open, changes()]).toEqual([false, []]);
    closed();
  });

  test("what is typed as it opens is a search, where there is one", async () => {
    for (const [page, more] of [["appearance", 1], ["web", 1], ["library", 0], ["project", 0], ["tools", 0]] as const) {
      const before = view.search.focused;
      setUi({ settings_open: true, settings_page: page });
      await settle();
      expect([page, view.page, view.search.focused - before]).toEqual([page, page, more]);
      setUi({ ide_open: true });
      await settle();
      expect([page, view.search.focused - before]).toEqual([page, more]); // once: the keyboard is the user's then
      await escape();
    }
  });

  test("asked for again before the core knows that it closed, it opens again", async () => {
    await points("settings");
    core.on("view.focus", () => LATER);
    await escape();
    focus("");
    await points("shortcuts"); // ⌘/, right after: heard before the answer to the closing
    core.finish(core.running("view.focus"), {});
    await settle();
    expect([shell().length, view.page, view.tab]).toEqual([1, "alerts", 1]);
  });

  test("the core's focus opens it at the setting it points at, and closing it gives the focus back", async () => {
    for (const [target, page, more] of [["web_pair", "web", { tab: 0, sought: "web_pair" }], ["codex_accounts", "harnesses", { harness: "codex" }], ["mods_enabled", "tools", { tab: 4 }], ["project_files", "project", {}], ["", "project", {}]] as const) {
      sent.length = 0;
      await points(target ? `settings:${target}` : "settings");
      expect([focuses(), shell().length, view.page]).toEqual([[], 1, page]); // (it is there already)
      expect(view).toMatchObject(more);
      await escape();
      expect([focuses(), at()]).toEqual([[""], ""]);
      closed();
    }
  });

  test("it stays while either still has it open, and nothing stays over the window when neither does", async () => {
    await open("web");
    setUi({ settings_open: false });
    await settle();
    expect(view.shell.is_open()).toBe(true);
    view.ask(cx, FORM);
    expect(view.dialog.is_open()).toBe(true);
    await points("");
    expect([view.shell, view.dialog, view.sure].map((overlay) => overlay.is_open())).toEqual([false, false, false]);
    closed();
  });

  test("it is open from the start when the store says so", async () => {
    await start({}, { settings_open: true });
    expect(shell()).toHaveLength(1);
    expect(view.selects.width.value()).toBe("");
    view.show("layout", cx);
    expect(view.selects.width.value()).toBe("320");
  });

  test("closed, no change of the store is looked into, wakes it or is subscribed to", async () => {
    for (const before of [async () => {}, async () => (await open("tools"), await escape())]) {
      await before();
      sent.length = 0;
      const drawn = redrawn;
      show({ settings: { memory_days: 30 }, status: { version: "2.0.1" }, jobs: { unread: 4 }, atlas: { unread: 2 }, sessions: { ses_1: { ...SEEN.sessions!.ses_1, title: "Other" } } });
      await settle();
      expect([redrawn - drawn, sent]).toEqual([0, []]);
    }
    await open("safety");
    const drawn = redrawn;
    show({ settings: { memory_days: 90 } });
    await settle();
    expect(redrawn - drawn).toBe(1); // open, it is drawn again
  });

  test("each of the core's widgets for Settings opens its own page", async () => {
    const PLACES: Record<string, object> = { shortcuts: { page: "alerts", tab: 1 }, settings: { page: "alerts", tab: 1 }, settings_tools: { page: "library", by: "tool" }, settings_crew: { page: "tools", tab: 3 }, settings_mods: { page: "tools", tab: 4 }, settings_instructions: { page: "instructions" } };
    for (const [widget, place] of Object.entries(PLACES)) {
      Object.assign(view, { page: widget === "shortcuts" ? "tools" : "alerts", tab: 1 });
      sent.length = 0;
      await points(widget);
      expect([widget, view.shell.is_open(), focuses()]).toEqual([widget, true, widget === "shortcuts" ? ["settings"] : []]);
      expect({ page: view.page, tab: view.tab, by: view.by }).toMatchObject(place);
      await escape();
      expect([widget, focuses().at(-1), at()]).toEqual([widget, "", ""]);
      closed();
    }
    // from one to the other while it is open
    await points("settings_crew");
    const before = redrawn;
    await points("settings_mods");
    expect([view.tab, redrawn > before]).toEqual([4, true]);
    // (the machines have a window of their own)
    await escape();
    await points("settings:machines");
    closed();
  });

  test("moving focus elsewhere while set_focus('settings') is in flight does not clobber the new focus", async () => {
    core.on("view.focus", () => LATER);
    setUi({ settings_open: true });
    await settle();
    await points("palette"); // before the core has done what it was told
    core.finish(core.running("view.focus"), {});
    await settle();
    expect([focuses(), at(), view.shell.is_open()]).toEqual([["settings"], "palette", false]);
  });

  test("a refusal to have the core's focus on it is said", async () => {
    core.on("view.focus", () => refuse("busy", "Not while it starts."));
    setUi({ settings_open: true });
    await settle();
    expect([focuses(), toasts]).toEqual([["settings"], [["Not while it starts.", "danger"]]]);
  });

  test("the window's own flag has the core look at Settings too, which is when it gathers the lists", async () => {
    setUi({ settings_open: true });
    await settle();
    expect([focuses(), at()]).toEqual([["settings"], "settings"]);
    await escape();
    expect([focuses(), at()]).toEqual([["settings", ""], ""]);
    // closed before the core has answered: it does not come back, and the core is not left there
    sent.length = 0;
    setUi({ settings_open: true });
    draw();
    view.shell.close();
    await settle();
    expect([focuses(), at(), view.shell.is_open()]).toEqual([["settings", ""], "", false]);
    closed();
    // and opened again before the core knows it was closed
    await open();
    view.shell.close();
    await Promise.resolve();
    await Promise.resolve();
    setUi({ settings_open: true });
    await settle();
    expect([focuses(), at(), view.shell.is_open()]).toEqual([["", "settings"], "settings", true]);
  });

  test("it goes when the window goes elsewhere, and asks nothing over that", async () => {
    const WAYS: [string, () => void, string[]][] = [
      ["notifications", () => focus("notifications"), []],
      ["Atlas", () => focus("atlas:chat"), []],
      ["nothing", () => focus(""), []],
      ["jobs", () => show({ desk: { left_tab: "jobs" } }), [""]],
      ["home", () => show({ desk: { atlas_open: true } }), [""]],
      ["palette", () => setUi({ palette_open: true }), [""]],
    ];
    for (const [name, go, released] of WAYS) {
      for (const typed of ["nothing", "a form", "a row"]) {
        await start();
        await open("web");
        if (typed === "a form") {
          view.ask(cx, FORM);
          field("address").set_value("docs");
          expect(view.dialog.dirty).toBe(true);
        }
        if (typed === "a row") {
          view.edits.web_listen.edit();
          view.edits.web_listen.type("1.2.3.4:5");
        }
        go();
        await settle();
        expect([name, typed, view.shell.is_open(), view.dialog.is_open(), question, layers, store.getState().ui.settings_open]).toEqual([name, typed, false, false, null, [], false]);
        expect([name, focuses()]).toEqual([name, released]); // what has the focus now keeps it
        closed();
      }
    }
    // a change that goes nowhere leaves it
    await start();
    await open("web");
    show({ navigation: { left_open: false }, sessions: undefined });
    await settle();
    expect(view.shell.is_open()).toBe(true);
  });

  test("what the window opened over it stays, whatever is typed under that", async () => {
    for (const typed of ["nothing", "a form", "a form that is asked about", "a row"]) {
      await start();
      await open("web");
      if (typed.startsWith("a form")) {
        view.ask(cx, FORM);
        field("address").set_value("docs");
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
      put({ question: asked }); // the worst of it: still asked when Settings goes
      expect([typed, layers.map(({ owner }) => under.indexOf(owner))]).toEqual([typed, [...under.keys(), -1]]);
      setUi({ palette_open: true });
      await settle();
      expect([typed, layers.length, layers[0]?.owner === palette, palette.is_open(), question]).toEqual([typed, 1, true, true, null]);
      closed();
    }
  });

  test("closed while something is still done, it does not take the focus back", async () => {
    for (const [name, go, asked, to] of [["another place", () => points("notifications"), [], "notifications"], ["Escape", escape, [""], ""], ["nothing", async () => {}, [], "settings"]] as [string, () => Promise<void>, string[], string][]) {
      await start();
      await open("web");
      core.on("web.set_access", () => LATER);
      await flip("web_access", false);
      await go();
      core.finish(core.running("web.set_access"), {});
      await settle();
      expect([name, focuses(), at(), view.shell.is_open()]).toEqual([name, asked, to, name === "nothing"]);
    }
  });

  test("the palette is opened from it after it has closed", async () => {
    await open("alerts/Keyboard shortcuts");
    last(named("Button", "shortcuts-open")[0], "on_click")({}, cx);
    expect([ran, store.getState().ui.settings_open]).toEqual([["palette"], false]);
    await settle();
    expect([view.shell.is_open(), focuses()]).toEqual([false, [""]]);
  });

  test("settings_pending clears on ack and clicking an Atlas notification preserves its new inbox focus", async () => {
    await start({ navigation: { ...SEEN.navigation, focus: "atlas" } });
    setUi({ settings_open: true, settings_pending: true });
    await settle();
    expect([at(), store.getState().ui.settings_pending]).toEqual(["settings", null]);
    sent.length = 0;
    await points("atlas:inbox");
    expect([view.shell.is_open(), sent, at()]).toEqual([false, [], "atlas:inbox"]);
  });

  test("early Escape on Settings opened over Atlas cancels in-flight set_focus and ignores late echo", async () => {
    await start({ navigation: { ...SEEN.navigation, focus: "atlas" } });
    core.on("view.focus", () => LATER);
    setUi({ settings_open: true, settings_pending: true });
    await settle();
    expect(view.shell.is_open()).toBe(true);
    await escape(); // before the core has its focus there
    expect([focuses(), view.shell.is_open()]).toEqual([["settings", ""], false]);
    await points("settings"); // which it says late
    expect(view.shell.is_open()).toBe(false);
    focus("");
    for (const id of core.runningAll("view.focus")) core.finish(id, {});
    await settle();
    expect(view.shell.is_open()).toBe(false);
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
    // an update that waits is counted, but not once the user said later
    const badges = () => rail().filter(({ component }) => component === "Badge").map(({ args }) => args[0]);
    const seen = [badges()];
    for (const update of [{ state: "available" }, { state: "ready" }, { state: "available", later: true }, { state: "checking" }]) {
      show({ status: { update: { checks: true, later: false, signed: true, ...update } } });
      await settle();
      seen.push(badges());
    }
    expect(seen).toEqual([[], ["1"], ["1"], [], []]);
  });

  test("a search finds settings, not only pages, and a click goes to one and marks it", async () => {
    view.search.set_value("daily spend jobs");
    expect(rows()).toHaveLength(1);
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
    expect([view.page, view.harness, view.sought]).toEqual(["harnesses", "codex", "codex-model"]);
    view.search.set_value("nest subfolders"); // the hints count too
    expect(rows().map(([label]) => label)).toEqual(["Tidy project list, in Sessions & Files"]);
  });

  test("the button goes back to what is on screen, by its name", async () => {
    const label = () => last(named("Button", "settings-return")[0], "label");
    const seen = async (views: object) => (show(views), await settle(), label());
    expect(label()).toBe("Return to Fix the build");
    expect(await seen({ sessions: { ses_1: { ...SEEN.sessions!.ses_1, title: "A title that is far too long for a button to have" } } })).toBe("Return to A title that is far too lon…");
    expect(await seen({ desk: { session: undefined } })).toBe("Return to One"); // the project's
    expect(await seen({ desk: { project: undefined } })).toBeUndefined(); // the × is there still
    for (const [component, id] of [["Button", "settings-return"], ["IconButton", "settings-close"]]) {
      await start();
      await open("alerts");
      view.search.set_value("pairing");
      last(named(component, id)[0], "on_click")({}, cx);
      await settle();
      expect([id, view.shell.is_open(), view.page, store.getState().ui.settings_open]).toEqual([id, false, "alerts", false]);
    }
  });

  test("it is made as the other dialogs are: from edge to edge, with no footer", async () => {
    const [modal] = shell();
    const calls = modal.calls.map(({ name }) => name);
    expect([calls.includes("frameless"), last(modal, "width"), calls.filter((name) => /^(submit_label|on_submit|footer_action|description)$/.test(name))]).toEqual([true, WIDTHS.settings, []]);
    expect(named("ListDetailShell")[0].args.slice(0, 2)).toEqual(["settings", ""]);
  });

  test("the search takes Enter to the first thing it finds, and stays with nothing to find", async () => {
    // a label is found by its letters in order, as the list finds it, and the words as they are
    for (const [query, page] of [["pair", "web"], ["harnss", "harnesses"], ["job limits", "atlas"], ["zzzq", "atlas"]]) {
      view.search.set_value(query);
      view.search.fire("submit");
      await settle();
      expect([query, view.page, view.search.value(), view.shell.is_open()]).toEqual([query, page, "", true]);
    }
  });
});

describe("the switches", () => {
  const on = (id: string) => last(all(control(view, id))[0], "checked");
  const disabled = (id: string) => last(all(control(view, id))[0], "disabled");
  const hint = (id: string) => last(all(setting(view, id)).find(({ component }) => component === "SettingRow")!, "description");
  const own = (name: string, value: unknown) => ({ type: "setting.set", setting: { name, value } });
  const pi = (extension: string, on: boolean) => ({ type: "agent.extension", harness: "pi", extension, on });
  const flags = (harness: string, on: boolean) => ({ type: "agent.configure", harness, set: { kind: "skip_permissions", on }, place: { default: true } });
  const plain = (type: string) => (on: boolean) => ({ type, on });
  /** Of each: how it is in what is seen at first, and what is sent. */
  const SENT: Record<string, [boolean, (on: boolean) => object]> = {
    reduce_motion: [false, (on) => own("reduce_motion", on)], dim_panes: [true, (on) => own("dim_panes", on)], keep_sessions: [true, (on) => own("keep_sessions", on)], tidy_projects: [false, (on) => own("tidy_projects", on)],
    agent_notify: [true, (on) => own("atlas_notifications", on)], bell_dock: [true, (dock_badge) => own("notifications", { dock_badge })],
    claude_skip_permissions: [true, (on) => flags("claude", on)], codex_full_access: [false, (on) => flags("codex", on)],
    claude_usage_statusline: [true, (status_line) => ({ type: "usage.set_sources", harness: "claude", status_line })], claude_usage_background: [false, (background) => ({ type: "usage.set_sources", harness: "claude", background })],
    pi_ext_guardrails: [true, (on) => pi("guardrails", on)], pi_ext_shell: [true, (on) => pi("shell", on)], pi_ext_agents: [true, (on) => pi("agents", on)], pi_ext_model_rules: [true, (on) => pi("model-rules", on)], pi_ext_action_items: [true, (on) => pi("action-items", on)],
    mods_enabled: [true, plain("plugin.set_enabled")], mod_allow_hide_rows: [false, plain("plugin.allow_hide_rows")], atlas_learns: [true, plain("memory.set_enabled")], jobs_paused: [false, (on) => ({ type: on ? "job.pause" : "job.resume", which: { all: true } })],
    remote_machines: [true, plain("machine.set_enabled")], machines_reachable: [false, plain("machine.set_reachable")], web_access: [true, plain("web.set_access")], update_checks: [true, plain("update.set_check")],
  };

  test("each shows what the core has, and sends a command that the core takes", async () => {
    await open();
    expect(Object.keys(SWITCHES).sort()).toEqual(Object.keys(SENT).sort());
    for (const [id, [now, command]] of Object.entries(SENT)) {
      expect([id, on(id), disabled(id)]).toEqual([id, now, false]);
      sent.length = 0;
      await flip(id, true);
      await flip(id, false);
      expect(sent).toEqual([command(true), command(false)]); // (`settle` fails for one that the core doesn't know)
    }
    expect(toasts).toEqual([]);
  });

  test("not read yet, not readable, and not in this core are said, and never shown as off", async () => {
    await start(NOTHING);
    await open();
    expect([on("web_access"), disabled("web_access"), hint("web_access").split(" · ")[0]]).toEqual([false, true, "Not read yet"]);
    await start();
    await open();
    expect([disabled("web_access"), hint("web_access")]).toEqual([false, described("web_access").hint]);
    show({ settings: { extensions: [], choices: [], choices_problem: "choices.json: line 3" } });
    await settle();
    expect([hint("pi_ext_shell").split(" · ")[0], hint("codex_full_access").split(" · ")[0], disabled("codex_full_access")]).toEqual(["Not available yet", "Could not be read", true]);
    expect([lacking(undefined, []), lacking({}, [], "torn"), lacking({}, undefined), lacking({}, []), lacking({}, [1]), lacking({}, false)]).toEqual(["Not read yet", "Could not be read", "Not available yet", "None", "", ""]);
  });

  test("a stale press cannot send after the command is withdrawn", async () => {
    await open("web");
    show({ actions: { can: ["view.focus"] } });
    await settle();
    expect(disabled("web_access")).toBe(true);
    view.do(cx, { type: "web.set_access", on: false });
    await settle();
    expect(changes()).toEqual([]);
  });

  test("while the core is not connected they show what it last had and cannot be pressed, until it is back", async () => {
    await open("web");
    for (const state of ["connected", "reconnecting", "offline", "viewed_elsewhere", "connected"]) {
      const [drawn, off] = [redrawn, state !== "connected"];
      setUi({ core: { state, detail: "" } });
      await settle();
      expect([state, Object.keys(SENT).filter((id) => disabled(id) !== off), on("web_access"), hint("web_access").startsWith("Not connected")]).toEqual([state, [], true, off]);
      if (state === "reconnecting") expect(redrawn).toBeGreaterThan(drawn);
    }
  });

  test("what the user is asked about first is the window's to ask: no is no error", async () => {
    core.asksFirst("web.set_access", "Two browsers are cut off.");
    await open("web");
    await flip("web_access", false);
    expect([core.asks().length, view.sending]).toEqual([1, 1]); // it is asked, and the command waits for that
    core.userAnswersAll(false);
    await settle();
    expect([core.asks(), view.sending]).toEqual([[], 0]);
    expect([toasts, core.did.filter(({ command }) => command.type === "web.set_access"), view.sure.is_open()]).toEqual([[], [], false]);
  });

  /** A refusal that these settings would lift. */
  const lifted = (setting: SettingRef, ...also: SettingRef[]) => {
    const no = refuse("not_permitted", "Agents may not do that.");
    Object.assign(no.refusal, { lift: { setting, also } });
    return no;
  };

  test("a refusal is said, and what would lift it is offered by name and only changed on a press", async () => {
    await open("web");
    core.on("web.set_access", () => refuse("busy", "Not now."));
    await flip("web_access", false);
    expect([toasts, view.sure.is_open()]).toEqual([[["Not now.", "danger"]], false]);
    const policy = { change: { kind: "capability", role: "job", capability: "services", decision: "allow" }, place: { project: "prj_1" } } as const;
    core.on("web.set_access", () => lifted({ kind: "switch", command: "plugin.set_enabled" }, { kind: "policy", ...policy }));
    sent.length = 0;
    await flip("web_access", true);
    const said = named("ConfirmModal")[0].args[2];
    expect([said.includes("Agents may not do that."), said.includes("“Mods enabled”"), said.includes("in One"), sent.length]).toEqual([true, true, true, 1]);
    await sure();
    expect(sent.slice(1)).toEqual([{ type: "plugin.set_enabled", on: true }, { type: "policy.set", ...policy }]);
    // one that only the user can say to what is not offered
    toasts.length = 0;
    core.on("web.set_access", () => lifted({ kind: "setting", name: "close_confirm" }));
    await flip("web_access", true);
    expect([toasts, view.sure.is_open()]).toEqual([[["Agents may not do that.", "danger"]], false]);
  });
});

describe("an answer that comes late", () => {
  test("a refusal is still said, and the control is as it was when it opens again", async () => {
    await open("atlas/Memory");
    core.on("memory.set_retention", () => LATER);
    view.selects.retention.set_value("0");
    view.do(cx, { type: "memory.set_retention", days: 0 });
    await settle();
    await escape();
    core.finish(core.running("memory.set_retention"), refuse("busy", "Not now"));
    await settle();
    expect(toasts).toEqual([["Not now", "danger"]]);
    await open();
    expect(view.selects.retention.value()).toBe("90");
  });

  test("a refused edit resets after switching away and back to its page", async () => {
    await start({ settings: { ...SEEN.settings, job_pi: "/opt/pi" } });
    await open("web");
    core.on("web.set_listen", () => LATER);
    view.edits.web_listen.set_value("nowhere");
    view.do(cx, { type: "web.set_listen", at: { address: "127.0.0.1:1" } });
    await settle();
    view.show("appearance", cx);
    core.finish(core.running("web.set_listen"), refuse("busy"));
    await settle();
    view.show("web", cx);
    expect(view.edits.web_listen.value()).toBe("127.0.0.1:7433");
  });

  test("is of the form that sent it: a newer one keeps what is typed, and is not closed", async () => {
    await open("web");
    core.on("web.set_listen", () => LATER);
    view.ask(cx, FORM);
    await fill({ address: "127.0.0.1:1" });
    view.dialog.dismiss();
    await settle();
    view.ask(cx, { ...FORM, title: "Newer" });
    field("address").set_value("127.0.0.1:2");
    core.finish(core.running("web.set_listen"), {});
    await settle();
    expect([view.form.title, field("address").value(), view.dialog.is_open()]).toEqual(["Newer", "127.0.0.1:2", true]);
  });

  test("what a form goes on with is left when it was edited since: the newer draft stays", async () => {
    for (const edited of [false, true]) {
      await start();
      await open("web");
      core.on("web.set_listen", () => LATER);
      const then: object[] = [];
      view.ask(cx, { ...FORM, then: (reply: object) => void then.push(reply) });
      await fill({ address: "127.0.0.1:1" });
      if (edited) field("address").set_value("127.0.0.1:2");
      core.finish(core.running("web.set_listen"), {});
      await settle();
      expect([edited, then.length, view.dialog.is_open(), view.form && field("address").value(), view.busy]).toEqual(edited ? [true, 0, true, "127.0.0.1:2", false] : [false, 1, false, null, false]);
    }
  });

  test("a change of one setting does not take what is typed in another", async () => {
    await open("atlas/Atlas");
    view.edits.pi_path.set_value("/half/typ");
    show({ atlas: { name: "Hermes" } });
    await settle();
    expect([view.edits.agent_name.value(), view.edits.pi_path.value()]).toEqual(["Hermes", "/half/typ"]);
  });

  test("the last change is undone, until something else was changed", async () => {
    await open("web");
    core.on("agent.configure", () => (show({ atlas: { last_change: "chg_7" } }), { change: "chg_7" }));
    core.on("ledger.undo", () => ({ undone: ["chg_7"], skipped: [] }));
    await flip("codex_full_access", true);
    await press("undo");
    expect([sent.at(-1), toasts]).toEqual([{ type: "ledger.undo", what: { kind: "change", change: "chg_7" } }, [["Undone", "success"]]]);
    await flip("codex_full_access", true);
    const disabled = () => last(named("Button", "undo")[0], "disabled");
    expect(disabled()).toBe(false);
    setUi({ core: { state: "offline", detail: "" } });
    await settle();
    expect(disabled()).toBe(true);
    show({ atlas: { last_change: "chg_8" } });
    await settle();
    expect(named("Button", "undo")).toEqual([]);
  });
});

describe("undo", () => {
  test("that was done already, and so comes without a reply, is said as done", async () => {
    await open("web");
    core.on("agent.configure", () => (show({ atlas: { last_change: "chg_7" } }), { change: "chg_7" }));
    core.on("ledger.undo", () => refuse("already_done"));
    await flip("codex_full_access", true);
    await press("undo");
    expect([sent.at(-1).type, toasts]).toEqual(["ledger.undo", [["Undone", "success"]]]);
  });

  test("that found it changed since says that nothing was undone", async () => {
    await open("web");
    core.on("agent.configure", () => (show({ atlas: { last_change: "chg_7" } }), { change: "chg_7" }));
    core.on("ledger.undo", () => ({ undone: [], skipped: [] }));
    await flip("codex_full_access", true);
    await press("undo");
    expect(toasts).toEqual([["Nothing was undone: it was changed again since.", "warning"]]);
  });
});

describe("the forms", () => {
  beforeEach(() => open("web"));
  const submit = () => named("FormModal", view.dialog)[0];

  test("ask before what was typed is lost, and cannot be sent half filled", async () => {
    view.ask(cx, FORM);
    expect([view.dialog.dirty, last(submit(), "submit_disabled")]).toEqual([false, true]);
    field("address").set_value("docs");
    expect([view.dialog.dirty, last(submit(), "submit_disabled")]).toEqual([true, false]);
    field("address").set_value("");
    expect(view.dialog.dirty).toBe(false);
    last(submit(), "on_submit")(cx);
    await settle();
    expect(changes()).toEqual([]);
  });

  test("stay open with the reason when the core refuses, and close when it does not", async () => {
    view.ask(cx, FORM);
    core.on("web.set_listen", () => refuse("busy", "Already taken"));
    await fill({ address: "127.0.0.1:1" });
    expect([view.dialog.is_open(), named("Text", "Already taken").length]).toEqual([true, 1]);
    core.on("web.set_listen", () => ({}));
    last(submit(), "on_submit")(cx);
    last(submit(), "on_submit")(cx); // once is enough
    await settle();
    expect([view.dialog.is_open(), changes().length]).toEqual([false, 2]);
  });
});

describe("what is worked out", () => {
  test("the terminal's text stays within 9 to 28 points, below which is the theme's own", () => {
    for (let pt = 0, i = 0; i < 40; i++) expect((pt = stepText(pt, 1)) >= 9 && pt <= 28).toBe(true);
    expect([stepText(9, -1), stepText(28, 1), stepText(14, -1)]).toEqual([0, 28, 13]);
  });

  test("every setting of the core has a place, and only a page or a setting is one", () => {
    // what the core's types have, by their names: `SHOWN` has each (or the typecheck fails), and each is a setting with words and a place
    const types = readFileSync(`${ROOT}../../schema/v2/protocol.gen.ts`, "utf8");
    const names = [...types.match(/export type SettingName = ([^;]*);/)![1].matchAll(/"(\w+)"/g)].map(([, name]) => name);
    const fields = [...types.match(/export type SettingsView = \{ (.*), \};/)![1].matchAll(/(\w+)\??: /g)].map(([, name]) => name).filter((name) => name !== "settings");
    expect([Object.keys(SHOWN.set).sort(), Object.keys(SHOWN.view).sort()]).toEqual([names.sort(), fields.sort()]);
    // … that a search finds, on a page there is
    const found = new Map<string, { label: string; place: string }>(index().map((one: { id: string; label: string; place: string }) => [one.id, one]));
    for (const id of [...Object.values(SHOWN.set), ...Object.values(SHOWN.view), ...Object.keys(SWITCHES)] as string[])
      expect([id, Boolean(found.get(id)?.label), PAGES.some(([page]: string[]) => page === found.get(id)?.place.split(".")[0])]).toEqual([id, true, true]);
    for (const { id, hint, place } of index()) if (id && described(id).hint === hint) expect([id, placeFor(id)?.page]).toEqual([id, place.split(".")[0]]);
    expect([found.get(SHOWN.set.stall_minutes)!.place, SHOWN.view.plugins_paused, SHOWN.view.memory_links]).toEqual(["tools.3", "mods-paused", "memory-links"]);
    expect([placeFor("web"), placeFor("codex_accounts"), placeFor("job_limits"), placeFor("nothing"), placeFor("")]).toEqual([{ page: "web", tab: undefined }, { page: "harnesses", tab: "codex" }, { page: "atlas", tab: 2 }, undefined, undefined]);
    for (const [id, place] of MORE) expect([id, PAGES.some(([page]: string[]) => page === place.split(".")[0])]).toEqual([id, true]);
    expect(new Set(MORE.map(([id]: string[]) => id)).size).toBe(MORE.length);
  });

  test("a search has the exact name first, and letters in their order only when no words match", () => {
    const labels = (query: string) => search(index(), query).map(({ label }: { label: string }) => label);
    expect(labels("kit gallery")[0]).toBe("Kit Gallery");
    expect(labels("appearance")[0]).toBe("Appearance");
    expect(search(index(), "stall threshold").map(({ id }: { id: string }) => id)).toEqual([SHOWN.set.stall_minutes]);
    expect(labels("kt gllry")).toEqual(["Kit Gallery"]);
    expect([labels("  "), labels("zzzq")]).toEqual([[], []]);
    expect(labels("a").length).toBeLessThanOrEqual(40);
  });
});
