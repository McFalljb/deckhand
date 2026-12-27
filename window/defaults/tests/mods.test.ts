// The Mods page. (What draws them: mods.ts.)
import { beforeEach, describe, expect, test } from "bun:test";
import { readdirSync } from "node:fs";
import { lint } from "../../../scripts/check-ui-kit.mjs";
import { all, last, ROOT } from "./load";
import { ADDS, answers, asked, BAD, begin, button, change, choose, COMMANDS, confirm, copied, cx, draw, files, focused, FOLDER, GIT, HASH, ITEMS, manifest, mod, model, Mods, named, NEW, of, OFF, open, press, read, REPO, rig, row, rows, said, sent, settle, shown, start, State, toasts, UPDATE, view, views, watchers, worker } from "./mods";
beforeEach(begin);

describe("the files", () => {
  test("the core's table was read whole", () => {
    expect(COMMANDS.size).toBe([...read(`${REPO}src/core/command_table.odin`).matchAll(/^\t\{type = "/gm)].length);
  });

  test("the page is over the work area, between Jobs and Atlas, and leaves the sidebar beside it", () => {
    expect(JSON.parse(read(`${ROOT}panels/mods/panel.json`))).toEqual({ slot: "work", order: 45, not_yet: true });
    expect(read(`${ROOT}layouts/main.json`)).toContain('"slot": "work"');
  });

  for (const file of readdirSync(`${ROOT}panels/mods`).filter((one) => one.endsWith(".js"))) {
    test(`${file} keeps to the kit, and names no approval`, () => {
      const source = read(`${ROOT}panels/mods/${file}`);
      expect(lint(source, file)).toEqual([]);
      expect(source).not.toMatch(/kit-lint-allow|["'`]mod_(approve|propose)/);
    });
  }

  test("what a capability allows is said in the words of the window's own prompt", () => {
    const prompt = [...read(`${REPO}window/src/protected.rs`).matchAll(/^        "(\w+)" => \("([^"]+)", (true|false)\),$/gm)];
    expect(prompt).toHaveLength(9);
    for (const [, name, text, warns] of prompt) expect([name, ...model.capability(name)]).toEqual([name, text, warns === "true"]);
  });
});

describe("closed", () => {
  test("it draws nothing, asks for nothing, and no change draws it", () => {
    start(Mods);
    const drawn = draw();
    expect(drawn.map((one) => one.component)).toEqual(["div"]);
    expect(drawn[0].calls.map((call) => call.name)).toEqual(["hidden"]); // so the work area under it has the mouse
    const before = watchers.map((one) => one.value);

    const moved = change({
      mods: { items: [] }, atlas: { mods: { paused: true, items: [mod("other", "Other")] }, pending: 4 }, sessions: { current: 9, open: [{ id: 9 }] }, workspaces: { items: [{ id: 1 }] },
      navigation: { page_detail: { page: "mods", id: "other" } }, ui: { palette_open: true },
    });
    expect(moved).toBe(0);
    watchers.forEach((one, i) => expect(one.select(views)).toBe(before[i]));
    expect(sent).toEqual([]);
    expect(view.question.is_open()).toBe(false);
  });
});

describe("opening and closing", () => {
  test("a panel opens it, and closing gives back that alone", async () => {
    start(Mods);
    expect(change({ ui: { mods_open: true } })).toBeGreaterThan(0);
    await settle();
    expect(sent.map((one) => one.type)).toEqual(["mod_list", "atlas_overview"]);
    press("mods-close");
    expect(views.ui.mods_open).toBe(false);
    expect(of("set_left_tab")).toEqual([]);
    expect(named("WorkspacePage")).toEqual([]);
  });

  test("the core's left column opens it, and closing gives both back", async () => {
    await open({ ui: {}, navigation: { left_tab: "mods" } });
    expect(named("WorkspacePage")).toHaveLength(1);
    change({ ui: { mods_open: true } });
    press("mods-close");
    expect(views.ui.mods_open).toBe(false);
    expect(of("set_left_tab")).toEqual([{ type: "set_left_tab", tab: "sessions", keep_layout: true }]);
  });

  test("a question does not outlive the page", async () => {
    await open();
    choose("Git Tools");
    press("mod-disable");
    expect(view.question.is_open()).toBe(true);
    const over = new State("OverlayState", []); // another panel's
    over.open();
    change({ ui: { mods_open: false } });
    expect([view.question.is_open(), over.is_open()]).toEqual([false, true]);
    expect(draw()).toHaveLength(1);
  });
});

describe("the list", () => {
  test("counts what runs, waits, is off and is quarantined", async () => {
    await open();
    const status = last(named("WorkspacePage")[0], "status");
    expect(all(status).filter((one) => one.component === "Badge").map((one) => one.args[0])).toEqual(["1 running", "2 pending", "1 disabled", "1 quarantined"]);
  });

  test("what needs you comes first, by name, and what was used stays where it is until the page closes", async () => {
    const needing = (...ids: string[]) => ({ atlas: { mods: { enabled: true, items: ITEMS.map((one) => ({ ...one, needs_you: ids.includes(one.id) })) } } });
    await open(needing("up", "new", "zold"));
    const first = ["New Thing", "Updated", "Bad One", "Git Tools", "Off One", "Old One"]; // an archived one waits for nothing
    expect(rows()).toEqual(first);
    press("mod-review"); // of the first one, which nobody chose
    change(needing("up", "off"));
    expect([rows(), named("Row").filter((one) => last(one, "selected")).map((one) => last(one, "label"))]).toEqual([first, ["New Thing, Pending approval"]]);
    change({ ui: { mods_open: false } });
    await settle();
    change({ ui: { mods_open: true } });
    await settle();
    expect(rows()).toEqual(["Off One", "Updated", "Bad One", "Git Tools", "New Thing", "Old One"]);
  });

  test("each filter leaves its own, and every mod is under one of them", async () => {
    await open();
    const under = (filter: string) => (view.filter.set_value(filter), rows());
    expect(under("all")).toEqual(["Bad One", "Git Tools", "New Thing", "Off One", "Old One", "Updated"]);
    expect(under("running")).toEqual(["Git Tools"]);
    expect(under("pending")).toEqual(["New Thing", "Updated"]);
    expect(under("disabled")).toEqual(["Off One"]);
    expect(under("quarantined")).toEqual(["Bad One"]);
    expect(under("archived")).toEqual(["Old One"]);
  });

  test("a search is by name, id, words and capabilities; with nothing left it says so and can be cleared", async () => {
    await open();
    view.search.set_value("EXEC tools");
    expect(rows()).toEqual(["Git Tools"]);
    view.search.set_value("nothing like it");
    expect(rows()).toEqual([]);
    expect(named("ListDetailShell")[0].calls.find((call) => call.name === "empty_list")!.args[0]).toBe("No mods match");
    press("mods-clear");
    expect(rows()).toHaveLength(6);
  });

  test("a row has its version, hash, state, capabilities and strikes", async () => {
    await open();
    const words = (name: string) => all({ drawn: row(name) }).filter((one) => ["Text", "Badge", "StatusPill"].includes(one.component)).map((one) => one.args.at(-1));
    expect(words("Git Tools")).toEqual(["Git Tools", "Running", "git · v1.2.0 · gggggggg", "display", "exec"]);
    expect(words("Bad One")).toEqual(["Bad One", "Quarantined", "bad · v1.2.0 · bbbbbbbb", "display", "3 of 3 strikes"]);
  });

  test("without mods it says where they go and where to start from", async () => {
    await open({ atlas: { mods: { enabled: true, items: [] } }, mods: { items: [] } });
    expect(named("EmptyState")[0].args[0]).toBe("No mods installed");
    expect(said()).toContain(FOLDER);
    expect(said()).toContain("examples/mods");
  });

  test("before the core has its list, what runs is there already; without either it is reading", async () => {
    await open({ atlas: { mods: undefined } });
    expect(rows()).toEqual(["git"]);
    change({ mods: { items: [] } });
    expect(named("EmptyState")[0].args[0]).toBe("Reading the mods…");
  });

  test("mods that are off or paused are said to be, with the way back", async () => {
    await open({ atlas: { mods: { enabled: true, paused: true, items: [{ ...GIT, status: "disabled" }] } } });
    expect(said()).toContain("Paused");
    press("mods-resume");
    change({ atlas: { mods: { enabled: false, paused: false, items: [{ ...GIT, status: "disabled" }] } } });
    press("mods-enable");
    expect(sent.slice(-2)).toEqual([{ type: "set_mods_paused", paused: false }, { type: "set_mods_enabled", on: true }]);
  });

  test("no two controls share an id, and no state is in two places", async () => {
    await open();
    for (const name of rows()) {
      choose(name);
      const drawn = draw();
      const ids = drawn.filter((one) => ["Button", "IconButton", "ScrollArea", "ModSlot", "ListDetailShell", "WorkspacePage"].includes(one.component)).map((one) => one.args[0]);
      expect(ids.filter((id, i) => ids.indexOf(id) !== i)).toEqual([]);
      const states = drawn.flatMap((one) => one.args).filter((one) => one instanceof State);
      expect(states).toHaveLength(3);
      expect(new Set(states).size).toBe(3);
    }
  });
});

describe("a mod", () => {
  test("says what it is and what it may do, and warns of what reaches further", async () => {
    await open();
    choose("Git Tools");
    for (const text of ["Git Tools for everyone", GIT.hash, `${FOLDER}/git`, "0 of 3", "2 times, last 2h ago", "Can run any command on this Mac"]) expect(said()).toContain(text);
    const warned = named("Text").filter((one) => last(one, "ink") === "warning").map((one) => one.args[0]);
    expect(warned).toEqual(["Can run any command on this Mac"]);
    press("mod-copy-path");
    expect(copied).toEqual([`${FOLDER}/git`]);
  });

  test("a quarantined one has its error and what brings it back", async () => {
    await open();
    choose("Bad One");
    for (const text of ["failed 3 times in a row", BAD.last_error, "There is no reset", "Review & enable opens its prompt"]) expect(said()).toContain(text);
    expect(button("mod-disable")).toBeUndefined();
    expect(button("mod-reload")).toBeDefined();
  });

  test("one that is off says that turning it on is an approval", async () => {
    await open();
    choose("Off One");
    expect(said()).toContain("Turning it on is an approval");
    expect(draw().filter((one) => one.component === "Button").map((one) => last(one, "label")).filter((label) => /enable|approve/i.test(label ?? ""))).toEqual(["Review & enable…"]);
  });

  test("Deckhand's own prompt is a click away for each that it can ask about, and the click approves nothing", async () => {
    const HELD_NEW = mod("held", "Held New", { status: "disabled", hold: "disabled", approved_hash: "" });
    const HELD_UPDATE = mod("late", "Held Update", { ...UPDATE, id: "late", name: "Held Update", hold: "blamed" });
    await open({ atlas: { mods: { enabled: true, items: [...ITEMS, HELD_NEW, HELD_UPDATE] } } });
    for (const [{ id, name }, label] of [[OFF, "Review & enable…"], [BAD, "Review & enable…"], [HELD_NEW, "Review & enable…"], [HELD_UPDATE, "Review & enable…"], [NEW, "Review in Deckhand…"], [UPDATE, "Review in Deckhand…"]] as const) {
      choose(name);
      expect([name, last(button("mod-review"), "label")]).toEqual([name, label]);
      rig.sent = [];
      press("mod-review");
      expect(sent).toEqual([{ type: "review_mod", id }]); // already, with nothing awaited: later the window refuses it
      expect(last(button("mod-review"), "loading")).toBe(true);
      await settle();
      expect([sent, last(button("mod-review"), "loading")]).toEqual([[{ type: "review_mod", id }], false]);
    }
  });

  test("there is nothing to review of one that runs, is archived, or has no version to ask about", async () => {
    const EMPTY = mod("empty", "Empty One", { status: "disabled", hold: "disabled", hash: "", approved_hash: "" });
    await open({ atlas: { mods: { enabled: true, items: [...ITEMS, EMPTY] } } });
    for (const name of ["Git Tools", "Old One", "Empty One"]) {
      choose(name);
      expect([name, button("mod-review")]).toEqual([name, undefined]);
    }
  });

  test("a review that the window refuses is said", async () => {
    answers.review_mod = () => ({ ok: false, error: "there is no mod off" });
    await open();
    choose("Off One");
    press("mod-review");
    await settle();
    expect(toasts).toEqual(["there is no mod off"]);
  });

  test("one that is off is not pending when a new version comes: nothing asks about it", async () => {
    await open({ atlas: { mods: { enabled: true, items: [{ ...UPDATE, hold: "disabled" }] } }, mods: { items: [] } });
    expect(rows()).toEqual(["Updated"]);
    expect(last(row("Updated"), "label")).toBe("Updated, Disabled");
    expect(said()).toContain("so Deckhand does not ask about this version");
    view.filter.set_value("pending");
    expect(rows()).toEqual([]);
  });

  test("a waiting one says what it asks for, what it would add, and where the answer is given", async () => {
    await open();
    choose("New Thing");
    for (const text of ["in its own prompt", "Never approved", "Can open web pages", "This window does not know what this allows", "It would add", "Fetch it all", "lazygit --path 'it'\\''s here'"]) expect(said()).toContain(text);
    expect(button("action-fetch")).toBeUndefined();
    expect(button("launch-tui")).toBeUndefined();
    choose("Updated");
    expect(said()).toContain("the version you approved goes on running");
    expect(named("StatusPill").filter((one) => one.args[1] === "New")).toHaveLength(1); // send_text; it has display already
    expect(button("mod-reject")).toBeUndefined();
  });

  test("the core's own choice of a mod is followed, and the user's after it", async () => {
    await open({ navigation: { page_detail: { page: "mods", id: "off" } } });
    const selected = () => named("Row").filter((one) => last(one, "selected") === true).map((one) => last(one, "label"));
    expect(selected()).toEqual(["Off One, Disabled"]);
    choose("Bad One");
    expect(selected()).toEqual(["Bad One, Quarantined"]);
    change({ navigation: { page_detail: { page: "mods", id: "git" } } });
    expect(selected()).toEqual(["Git Tools, Running"]);
  });
});

describe("what can be done", () => {
  test("disabling, reverting and rejecting ask first; a refusal is said", async () => {
    await open();
    for (const [name, id, request] of [["Git Tools", "mod-disable", { type: "mod_disable", id: "git" }], ["Git Tools", "mod-revert", { type: "mod_revert", id: "git" }], ["New Thing", "mod-reject", { type: "mod_disable", id: "new" }]] as const) {
      choose(name);
      rig.sent = [];
      press(id);
      expect(view.question.is_open()).toBe(true);
      expect(named("ConfirmModal")[0].args[1]).toContain(name);
      expect(sent).toEqual([]);
      answers[request.type] = () => ({ ok: false, error: "no mod directory to record" });
      confirm();
      await settle();
      expect(sent).toEqual([request]);
      expect(toasts.at(-1)).toBe("no mod directory to record");
    }
  });

  test("a yes is for the version it was asked of", async () => {
    await open();
    choose("Git Tools");
    press("mod-disable");
    change({ atlas: { mods: { enabled: true, items: [{ ...GIT, hash: HASH("x") }] } } });
    confirm();
    expect(of("mod_disable")).toEqual([]);
    expect(toasts.at(-1)).toContain("changed meanwhile");
  });

  test("reload, refresh and the folder are commands of the core's", async () => {
    await open();
    choose("Git Tools");
    rig.sent = [];
    for (const id of ["mod-reload", "mods-refresh", "mods-reload", "mods-folder"]) {
      press(id);
      await settle();
    }
    expect(sent.filter((one) => !["mod_list", "atlas_overview"].includes(one.type))).toEqual([{ type: "mod_reload", id: "git" }, { type: "mod_check" }, { type: "mod_reload" }, { type: "open_workspace", path: FOLDER }]);
    expect(of("mod_list")).toHaveLength(3); // each may have changed what the mods add
    expect(views.ui.mods_open).toBe(false);
  });

  test("a card that does more than open its details has that as a button", async () => {
    await open({ atlas: { mods: { enabled: true, items: [{ ...GIT, open: "action:fetch", open_label: "Runs its action: Fetch it all" }, OFF] } } });
    press("mod-open");
    expect(of("mod_open")).toEqual([{ type: "mod_open", mod_id: "git" }]);
    choose("Off One");
    expect(button("mod-open")).toBeUndefined();
  });

  test("a button waits for its answer before it is pressed again", async () => {
    await open();
    choose("Git Tools");
    let answer: any;
    answers.mod_reload = () => new Promise((done) => (answer = done));
    press("mod-reload");
    press("mod-reload");
    expect(of("mod_reload")).toHaveLength(1);
    expect(last(button("mod-reload"), "loading")).toBe(true);
    answer({ ok: true, data: { warning: "May not stay disabled after restart." } });
    await settle();
    expect(last(button("mod-reload"), "loading")).toBe(false);
    expect(toasts.at(-1)).toBe("May not stay disabled after restart.");
  });
});

describe("what a mod adds", () => {
  test("its actions run as the mod, those its worker registered too", async () => {
    await open();
    choose("Git Tools");
    press("action-fetch");
    press("action-extra");
    expect(of("mod.action")).toEqual([{ type: "mod.action", mod_id: "git", action_id: "fetch" }, { type: "mod.action", mod_id: "git", action_id: "extra" }]);
  });

  test("its pane is live while it runs as approved", async () => {
    await open();
    choose("Git Tools");
    expect(named("ModSlot").map((one) => one.args)).toEqual([["mods-git-main", { mod: "git", pane: "main" }]]);
    change({ mods: { items: [] } });
    expect(named("ModSlot")).toEqual([]);
    expect(said()).toContain("It is shown while the mod runs.");
  });

  test("a command pane is typed into a new shell, each word quoted, and the user presses Return", async () => {
    await open();
    choose("Git Tools");
    press("launch-tui");
    press("launch-tui");
    await settle();
    expect(sent.slice(-2)).toEqual([{ type: "new_shell_tab", session: 7, cwd: "/w/app" }, { type: "send_text", tab_id: 41, text: "lazygit --path 'it'\\''s here'" }]);
    expect(of("send_text")[0].text).not.toContain("\n");
    expect(views.ui.mods_open).toBe(false);
    expect(toasts.at(-1)).toContain("Press Return");
  });

  test("a word of a manifest stays one word of the shell", () => {
    for (const word of ["a b", "$(id)", "`id`", "a;b", "A=1", "~", "*", "it's", '"', "\\", ""]) {
      const { stdout } = Bun.spawnSync(["/bin/sh", "-c", `printf '<%s>' ${model.commandLine({ command: word, args: [word] })}`]);
      expect(stdout.toString()).toBe(`<${word}><${word}>`);
    }
  });

  test("nothing runs without a session, or of a mod that does not run", async () => {
    await open({ sessions: { current: 0 } });
    choose("Git Tools");
    expect(last(button("launch-tui"), "disabled")).toBe(true);
    change({ sessions: { current: 7 }, atlas: { mods: { enabled: true, items: [{ ...GIT, hold: "disabled", status: "disabled" }] } } });
    expect(["action-fetch", "launch-tui"].map((id) => last(button(id), "disabled"))).toEqual([true, true]);
  });

  test("its links and events are listed", async () => {
    await open();
    choose("Git Tools");
    for (const text of ["[0-9a-f]{40}", "Opens its pane tui", "/pull/", "Runs its action fetch", "tab.*"]) expect(said()).toContain(text);
  });
});

describe("the keyboard", () => {
  const key = (keystroke: string) => draw().flatMap((one) => one.calls).filter((call) => call.name === "on_key_down").forEach((call) => call.args[0]({ keystroke }, cx));

  for (const [who, slices] of [["the core", { navigation: { left_tab: "mods" } }], ["a panel", { ui: { mods_open: true } }]] as const) {
    test(`goes to the search when ${who} opens the page, and once`, async () => {
      start(Mods);
      await settle();
      expect(focused).toBeUndefined();
      change(slices);
      await settle();
      expect(focused).toBe(view.search);
      rig.focused = "a filter";
      change({ atlas: { mods: { enabled: true, items: [{ ...GIT, hash: HASH("x") }] } } });
      await settle();
      expect(focused).toBe("a filter");
    });
  }

  test("goes to the page itself while there is no search, which is where its keys are heard", async () => {
    await open({ atlas: { mods: { enabled: true, items: [] } }, mods: { items: [] } });
    expect(focused).toBe(view.keys);
    const [heard] = draw().filter((one) => one.calls.some((call) => call.name === "on_key_down"));
    expect(all({ drawn: heard }).filter((one) => last(one, "track_focus") === view.keys)).toHaveLength(1);
  });

  test("goes to it again the next time, and not to one that was closed at once", async () => {
    await open();
    change({ ui: { mods_open: false } });
    rig.focused = "the terminal";
    change({ ui: { mods_open: true } });
    change({ ui: { mods_open: false } });
    await settle();
    expect(focused).toBe("the terminal");
    change({ ui: { mods_open: true } });
    await settle();
    expect(focused).toBe(view.search);
  });

  test("Escape closes the page whoever opened it, but not under a question", async () => {
    await open({ navigation: { left_tab: "mods" } });
    choose("Git Tools");
    press("mod-disable");
    key("escape");
    expect(views.ui.mods_open).toBe(true);
    view.question.close();
    key("a");
    expect(views.ui.mods_open).toBe(true);
    key("escape");
    expect(views.ui.mods_open).toBe(false);
    expect(of("set_left_tab")).toEqual([{ type: "set_left_tab", tab: "sessions", keep_layout: true }]);
  });
});

describe("the window goes on to something else", () => {
  /** What each does to the store. */
  const ELSEWHERE: Record<string, any> = {
    "Show Jobs": { navigation: { left_tab: "jobs" } },
    "All Jobs": { navigation: { left_tab: "all_jobs" } },
    Services: { navigation: { left_tab: "services" } },
    "Toggle Atlas": { atlas: { open: true } },
    "a page of Atlas's": { navigation: { focus_widget: "atlas", focus_target: "inbox" } },
    "a new job": { navigation: { focus_widget: "jobs", focus_target: "new" } },
    "a part of Settings": { navigation: { focus_widget: "settings_tools" } },
    "Settings, by a panel": { ui: { settings_open: true } },
    "Jobs, by a panel": { ui: { jobs_open: true } },
    "Atlas, by a panel": { ui: { atlas_open: true } },
  };
  for (const [name, slices] of Object.entries(ELSEWHERE)) {
    test(`${name} closes a page that a panel opened, and its question`, async () => {
      await open();
      choose("Git Tools");
      press("mod-disable");
      const over = new State("OverlayState", []); // what was opened there
      over.open();
      change(slices);
      expect([view.question.is_open(), over.is_open()]).toEqual([false, true]);
      await settle();
      expect(views.ui.mods_open).toBe(false);
      expect(shown).toHaveLength(1);
      // and it can be opened over that again
      change({ ui: { mods_open: true } });
      await settle();
      expect(named("WorkspacePage")).toHaveLength(1);
      expect(views.ui.mods_open).toBe(true);
    });
  }

  test("the core's own column going back to the sessions closes it too", async () => {
    await open({ navigation: { left_tab: "mods" } });
    change({ navigation: { left_tab: "sessions" } });
    await settle();
    expect(named("WorkspacePage")).toEqual([]);
  });

  test("a page that the core opened stays the core's, without its question", async () => {
    await open({ ui: {}, navigation: { left_tab: "mods" } });
    choose("Git Tools");
    press("mod-disable");
    change({ atlas: { open: true } });
    await settle();
    expect(view.question.is_open()).toBe(false);
    expect(of("set_left_tab")).toEqual([]);
  });

  test("what is no other page leaves it open", async () => {
    await open({ atlas: { open: true }, ui: { mods_open: true, jobs_open: true } });
    choose("Git Tools");
    press("mod-disable");
    for (const slices of [{ navigation: { left_tab: "mods" } }, { navigation: { focus_widget: "palette" } }, { atlas: { open: false } }, { ui: { jobs_open: false } }, { sessions: { current: 9 } }]) change(slices);
    await settle();
    expect([views.ui.mods_open, view.question.is_open()]).toEqual([true, true]);
  });
});

describe("answers that come late", () => {
  test("draw the page they are for, though a hook of the store opened it", async () => {
    const waiting: any = {};
    for (const type of ["mod_list", "atlas_overview"]) answers[type] = () => new Promise((done) => (waiting[type] = done));
    start(Mods);
    await settle();
    change({ navigation: { left_tab: "mods" } });
    await settle();
    const has = (id: string) => shown.some((one) => one.args[0] === id);
    expect([has("mods-page"), has("mods-folder")]).toEqual([true, false]);
    waiting.mod_list({ ok: false, error: "it is busy" });
    waiting.atlas_overview({ ok: true, data: { paths: { mods_dir: FOLDER } } });
    await settle(); // and nothing here draws it, nor does the store change
    expect(has("mods-folder")).toBe(true);
    expect(shown.some((one) => one.args[1] === "Could not read the mods: it is busy")).toBe(true);
  });

  /** `mod_list` is answered by hand, in any order. */
  const byHand = () => {
    const waiting: ((mods: any[]) => Promise<void>)[] = [];
    answers.mod_list = () => new Promise((done) => waiting.push((mods) => (done({ ok: true, data: { mods } }), settle())));
    return waiting;
  };
  const adds = (label: string) => [{ ...GIT, contributes: { ...ADDS, actions: [{ id: "fetch", label }] } }];

  test("an older list never takes the place of a newer one", async () => {
    const waiting = byHand();
    await open({ mods: { items: [] } });
    choose("Git Tools");
    view.read();
    await waiting[1](adds("Newer"));
    await waiting[0](adds("Older"));
    expect(said()).toContain("Newer");
    expect(said()).not.toContain("Older");
  });

  test("one of an earlier visit is dropped", async () => {
    const waiting = byHand();
    await open({ mods: { items: [] } });
    change({ ui: { mods_open: false } });
    change({ ui: { mods_open: true } });
    await settle();
    expect(waiting).toHaveLength(2);
    await waiting[0](adds("older"));
    expect(view.adds).toBeNull();
    change({ ui: { mods_open: false } });
    await waiting[1](adds("older")); // while it is closed
    expect(view.adds).toBeNull();
    change({ ui: { mods_open: true } });
    await settle();
    await waiting[2](adds("newer"));
    choose("Git Tools");
    expect(said()).toContain("newer");
  });

  test("what was said of another version is not shown for this one", async () => {
    const waiting = byHand();
    await open({ mods: { items: [] } });
    choose("Git Tools");
    await waiting[0](adds("of the old version"));
    change({ atlas: { mods: { enabled: true, items: [{ ...GIT, hash: HASH("x"), approved_hash: HASH("x") }] } } });
    expect(said()).not.toContain("of the old version");
    await settle();
    expect(waiting).toHaveLength(2); // the new version was asked about
    await waiting[1]([{ ...GIT, hash: HASH("x"), approved_hash: HASH("x"), contributes: { ...ADDS, actions: [{ id: "fetch", label: "of the new version" }] } }]);
    expect(said()).toContain("of the new version");
  });

  test("a shell that opened after the page was closed and opened again gets its command, and leaves the page", async () => {
    await open();
    choose("Git Tools");
    let opened: any;
    answers.new_shell_tab = () => new Promise((done) => (opened = done));
    press("launch-tui");
    choose("Bad One");
    change({ ui: { mods_open: false } });
    change({ ui: { mods_open: true } });
    opened({ ok: true, created_id: 41 });
    await settle();
    expect(of("send_text")).toHaveLength(1);
    expect(views.ui.mods_open).toBe(true);
  });
});
