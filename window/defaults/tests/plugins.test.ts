// The Mods page. (What draws it, and the core it is on: mods.ts.)
import { describe, expect, test } from "bun:test";
import { readdirSync } from "node:fs";
import { lint } from "../../../scripts/check-ui-kit.mjs";
import { all, last, ROOT } from "./load";
import { CAN, ADDS, BAD, button, changes, choose, confirm, copied, core, cx, draw, focused, FOLDER, GIT, HASH, ITEMS, LATER, link, mod, model, moved, named, NEW, NOTHING, of, OFF, OLD, open, own, press, read, refuse, REPO, rig, row, rows, runsNow, said, seen, sent, settle, setUi, show, shown, start, State, toasts, ui, UPDATE, view } from "./plugins";

const pages = () => named("WorkspacePage").length;
const selected = () => named("Row").filter((one) => last(one, "selected") === true).map((one) => last(one, "label"));
const offline = (state = "offline") => setUi({ core: { state } });

describe("the files", () => {
  test("the page is over the work area, between Jobs and Atlas, and leaves the sidebar beside it", () => {
    expect(JSON.parse(read(`${ROOT}panels/plugins/panel.json`))).toEqual({ slot: "work", order: 45 });
    expect(read(`${ROOT}layouts/main.json`)).toContain('"slot": "work"');
  });

  test("each keeps to the kit, and names no approval", () => {
    for (const file of readdirSync(`${ROOT}panels/plugins`).filter((one) => one.endsWith(".js"))) {
      const source = read(`${ROOT}panels/plugins/${file}`);
      expect(lint(source, file)).toEqual([]);
      // The only reference to approval can be a read of the allowed actions, never a command.
      expect(source).not.toMatch(/kit-lint-allow|(?<!can\.includes\(")plugin\.(approve|propose|prompt_reply)|confirm\.|["'`]mod_/);
    }
  });

  test("what a capability allows is said in the words of the window's own prompt", () => {
    const prompt = [...read(`${REPO}window/src/protected.rs`).matchAll(/^        Cap::(\w+) => \("([^"]+)", (true|false)\),$/gm)];
    expect(prompt).toHaveLength(11);
    const snake = (s: string) => s.replace(/([a-z])([A-Z])/g, "$1_$2").toLowerCase();
    for (const [, cap, text, warns] of prompt) {
      const name = snake(cap);
      expect([name, ...model.capability(name)]).toEqual([name, text, warns === "true"]);
    }
    const names = read(`${REPO}schema/v2/protocol.gen.ts`).match(/export type PluginCapability = ([^;]+);/)![1].match(/\w+/g)!;
    expect(names.filter((name) => model.capability(name)[0].startsWith("This window does not know"))).toEqual([]);
    expect(model.capability("time_travel")).toEqual(["This window does not know what this allows", true]);
  });
});

describe("closed", () => {
  test("it draws nothing, asks for nothing, and no change draws it", async () => {
    await start();
    const drawn = draw();
    expect(drawn.map((one) => one.component)).toEqual(["div"]);
    expect(drawn[0].calls.map((call) => call.name)).toEqual(["hidden"]); // so the work area under it has the mouse
    const before = moved;
    show({ plugins: seen(mod("other", "Other")), settings: { plugins_paused: true }, desk: { session: "ses_9" }, navigation: { page: "plugins", plugin: "other" } });
    runsNow();
    setUi({ palette_open: true });
    offline();
    await settle();
    expect([moved - before, sent, view.question.is_open()]).toEqual([0, [], false]);
  });
});

describe("opening and closing", () => {
  test("a panel opens it, and closing gives back that alone", async () => {
    await start();
    setUi({ plugins_open: true });
    await settle();
    expect([pages(), sent]).toEqual([1, [{ type: "atlas.overview" }]]); // the mods are seen already
    press("mods-close");
    await settle();
    expect([ui().plugins_open, of("view.left_tab"), pages()]).toEqual([false, [], 0]);
  });

  test("the core's left column opens it, and closing gives both back", async () => {
    await open({ desk: { left_tab: "plugins" } });
    expect(pages()).toBe(1);
    setUi({ plugins_open: true });
    press("mods-close");
    await settle();
    expect([ui().plugins_open, of("view.left_tab"), pages()]).toEqual([false, [{ type: "view.left_tab", tab: "sessions", keep_layout: true }], 0]);
  });

  test("one that is closed before the core has opened it stays closed", async () => {
    await start();
    setUi({ plugins_open: true, plugins_pending: true }); // the sidebar's press, whose command is under way
    await settle();
    core.on("view.left_tab", () => LATER);
    press("mods-close");
    show({ desk: { left_tab: "plugins" } });
    await settle();
    expect([pages(), ui().plugins_pending]).toEqual([0, undefined]);
    show({ desk: { left_tab: "sessions" } });
    core.finish(core.running("view.left_tab"), {});
    await settle();
    setUi({ plugins_open: true });
    expect(pages()).toBe(1);
  });

  test("a question does not outlive the page", async () => {
    await open();
    choose("Git Tools");
    press("mod-disable");
    expect(view.question.is_open()).toBe(true);
    const over = new State("OverlayState", []); // another panel's
    over.open();
    setUi({ plugins_open: false });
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
    await open();
    const first = ["Bad One", "New Thing", "Updated", "Git Tools", "Off One", "Old One"]; // an archived one waits for nothing
    expect(rows()).toEqual(first);
    press("mod-review"); // of the first one, which nobody chose
    show({ plugins: seen(GIT, mod("new", "New Thing"), UPDATE, { ...OFF, package: HASH("x") }, { ...BAD, state: "running" }, OLD, mod("added", "Added")) });
    await settle();
    expect([rows(), selected()]).toEqual([[...first, "Added"], ["Bad One, Running"]]);
    setUi({ plugins_open: false });
    setUi({ plugins_open: true });
    expect(rows()).toEqual(["Off One", "Updated", "Added", "Bad One", "Git Tools", "New Thing", "Old One"]);
  });

  test("each filter leaves its own, and every mod is under one of them", async () => {
    const more = [mod("drift", "Drifted", { state: "changed" }), mod("err", "Erring", { state: "broken" }), mod("still", "Still", { state: "approved" }), mod("halt", "Halted", { state: "paused" })];
    await open({ plugins: seen(...ITEMS, ...more) });
    const under = (filter: string) => (view.filter.set_value(filter), rows().sort());
    const each = {
      running: ["Drifted", "Git Tools"], pending: ["New Thing", "Updated"], disabled: ["Erring", "Halted", "Off One", "Still"], quarantined: ["Bad One"], archived: ["Old One"],
    };
    for (const [filter, names] of Object.entries(each)) expect([filter, under(filter)]).toEqual([filter, names]);
    expect(under("all")).toEqual(Object.values(each).flat().sort());
    const word = (name: string) => last(row(name), "label").split(", ")[1];
    expect(rows().sort().map((name) => [name, word(name)])).toEqual([
      ["Bad One", "Quarantined"], ["Drifted", "Changed on disk"], ["Erring", "Error"], ["Git Tools", "Running"], ["Halted", "Paused"], ["New Thing", "Pending approval"], ["Off One", "Disabled"], ["Old One", "Archived"], ["Still", "Off in plugin.toml"], ["Updated", "Update pending"],
    ]);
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
    expect(words("Git Tools")).toEqual(["Git Tools", "Running", `git · v1.2.0 · ${GIT.package.slice(0, 8)}`, "display", "exec"]);
    expect(words("Bad One")).toEqual(["Bad One", "Quarantined", `bad · v1.2.0 · ${BAD.package.slice(0, 8)}`, "display", "3 of 3 strikes"]);
  });

  test("without mods it says where they go and where to start from", async () => {
    await open({ plugins: {} });
    expect(named("EmptyState")[0].args[0]).toBe("No mods installed");
    for (const text of [FOLDER, "examples/plugins"]) expect(said()).toContain(text);
    press("mods-first");
    expect(changes()).toEqual([{ type: "plugin.reload", which: { all: true } }]);
  });

  test("not read yet, not to be read and none are three things", async () => {
    await start({ plugins: undefined });
    core.on("plugin.list", () => LATER);
    setUi({ plugins_open: true });
    await settle();
    const says = () => [named("EmptyState")[0].args[0], last(named("EmptyState")[0], "description")];
    expect(says()).toEqual(["Reading the mods…", undefined]);
    core.finish(core.running("plugin.list"), refuse("not_readable", "The folder can't be read."));
    await settle();
    expect(says()).toEqual(["The mods could not be read", "The folder can't be read."]);
    core.on("plugin.list", () => (show({ plugins: {} }), { plugins: [], enabled: true, paused: false }));
    press("mods-again");
    await settle();
    expect(says()[0]).toBe("No mods installed");
  });

  test("without a connection it shows what it knew and offers nothing to press, and asks again when it is back", async () => {
    await open();
    choose("Git Tools");
    offline();
    expect(said()).toContain("Deckhand is not connected. This is how the mods were.");
    const pressable = draw().filter((one) => ["Button", "IconButton"].includes(one.component) && !last(one, "disabled")).map((one) => one.args[0]);
    expect(pressable).toEqual(["mods-close", "mod-copy-path"]);
    expect(rows()).toHaveLength(6);
    const asked = of("atlas.overview").length;
    offline("connected");
    await settle();
    expect([of("atlas.overview").length - asked, last(button("mod-reload"), "disabled")]).toEqual([1, false]);

    await start({ plugins: undefined });
    offline();
    setUi({ plugins_open: true });
    await settle();
    expect([named("EmptyState")[0].args[0], sent]).toEqual(["Not read yet", []]);

    core.on("plugin.list", () => LATER);
    offline("connected");
    await settle();
    expect([named("EmptyState")[0].args[0], of("plugin.list").length]).toEqual(["Reading the mods…", 1]);
    core.finish(core.running("plugin.list"), refuse("not_readable", "The folder can't be read."));
    await settle();
    expect(named("EmptyState")[0].args[0]).toBe("The mods could not be read");

    press("mods-again");
    expect(named("EmptyState")[0].args[0]).toBe("Reading the mods…");
    await settle();
    expect(of("plugin.list").length).toBe(2);
  });

  test("mods that are off or paused are said to be, with the way back", async () => {
    await open({ settings: { plugins_paused: true }, plugins: seen({ ...GIT, state: "paused" }) });
    expect(said()).toContain("Mods are paused");
    press("mods-resume");
    show({ settings: { plugins_on: false }, plugins: seen({ ...GIT, state: "approved" }) });
    await settle();
    expect([said().includes("Mods are off."), said().includes("Mods are paused"), last(row("Git Tools"), "label")]).toEqual([true, false, "Git Tools, Mods are off"]);
    press("mods-enable");
    expect(changes()).toEqual([{ type: "plugin.pause_all", paused: false }, { type: "plugin.set_enabled", on: true }]);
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
    for (const text of ["Git Tools for everyone", GIT.package, `${FOLDER}/git`, "0 of 3", "2 times, last 2h ago", "Can run any command on this Mac"]) expect(said()).toContain(text);
    const warned = named("Text").filter((one) => last(one, "ink") === "warning").map((one) => one.args[0]);
    expect(warned).toEqual(["Can run any command on this Mac"]);
    press("mod-copy-path");
    expect([copied, toasts]).toEqual([[`${FOLDER}/git`], ["Path copied"]]);
  });

  test("a quarantined one has its error and what brings it back", async () => {
    await open();
    choose("Bad One");
    for (const text of ["failed 3 times in a row", BAD.last_error!, "There is no reset", "Review & enable opens its prompt"]) expect(said()).toContain(text);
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
    const HELD_NEW = mod("held", "Held New", { state: "disabled", approved: undefined, asks_for: [] });
    const HELD_UPDATE = mod("late", "Held Update", { state: "quarantined", package: HASH("w"), asks_for: ["exec"] });
    const PAUSED = mod("wait", "Paused New", { state: "paused", package: HASH("q"), asks_for: ["exec"] });
    await open({ plugins: seen(...ITEMS, HELD_NEW, HELD_UPDATE, PAUSED) });
    for (const [{ plugin: id, name }, label] of [[OFF, "Review & enable…"], [BAD, "Review & enable…"], [HELD_NEW, "Review & enable…"], [HELD_UPDATE, "Review & enable…"], [PAUSED, "Review in Deckhand…"], [NEW, "Review in Deckhand…"], [UPDATE, "Review in Deckhand…"]] as const) {
      choose(name);
      expect([name, last(button("mod-review"), "label")]).toEqual([name, label]);
      sent.length = 0;
      press("mod-review");
      expect(sent).toEqual([{ type: "review_mod", id }]); // already, with nothing awaited: later the window refuses it
      expect(last(button("mod-review"), "loading")).toBe(true);
      await settle();
      expect([sent, last(button("mod-review"), "loading")]).toEqual([[{ type: "review_mod", id }], false]);
    }
  });

  test("there is nothing to review of one that runs, is archived, or only changed on disk", async () => {
    await open({ plugins: seen(...ITEMS, mod("drift", "Drifted", { state: "changed", package: HASH("x") })) });
    for (const name of ["Git Tools", "Old One", "Drifted"]) {
      choose(name);
      expect([name, button("mod-review")]).toEqual([name, undefined]);
    }
    expect(said()).toContain("Its files are not the ones you approved");
  });

  test("a review that the window refuses is said", async () => {
    await open();
    own.review = { end: "refused", refusal: { code: "unsupported", message: "there is no mod off" } };
    choose("Off One");
    press("mod-review");
    await settle();
    expect(toasts).toEqual(["there is no mod off"]);
  });

  test("one that is off is not pending when a new version comes: nothing asks about it", async () => {
    await open({ plugins: seen({ ...UPDATE, state: "disabled" }) });
    expect(last(row("Updated"), "label")).toBe("Updated, Disabled");
    expect(said()).toContain("so Deckhand does not ask about this version");
    view.filter.set_value("pending");
    expect(rows()).toEqual([]);
  });

  test("a waiting one says what it asks for, what it would add, and where the answer is given", async () => {
    await open();
    choose("New Thing");
    for (const text of ["in its own prompt", "Never approved", "Can open web pages", "Can keep a program running", "It would add", "Fetch it all", "lazygit --path 'it'\\''s here'", "Watcher"]) expect(said()).toContain(text);
    expect(["action-fetch", "launch-tui"].map(button)).toEqual([undefined, undefined]);
    choose("Updated");
    expect(said()).toContain("the version you approved goes on running");
    expect(named("StatusPill").filter((one) => one.args[1] === "New")).toHaveLength(1); // send_text; it has display already
    expect(button("mod-reject")).toBeUndefined();
    show({ settings: { plugins_paused: true } });
    await settle();
    expect(said()).not.toContain("the version you approved goes on running");
    await open({ plugins: seen({ ...UPDATE,
      adds: { ...NOTHING, themes: [{ id: "sea", title: "Ocean", file: "ui/sea.json" }] },
      would_add: { ...NOTHING, layouts: [{ id: "tiny", title: "Minimal", file: "ui/tiny.json" }], panel_overrides: [{ panel: "status_bar", pane: "bar", title: "Compact" }] },
    }) });
    for (const text of ["Ocean", "Minimal", "status_bar", "Compact"]) expect(said()).toContain(text);
    expect(named("ModSlot")).toEqual([]);
  });

  test("an edit changes nothing of what runs until it is approved", async () => {
    const edited: typeof GIT = { ...GIT, generation: 7, state: "waiting_for_review", package: HASH("x"), asks_for: ["file_write"], would_add: { ...NOTHING, actions: [{ id: "wipe", title: "Wipe it" }] } } as const;
    await open({ plugins: seen(edited) });
    const under = (title: string) => all({ drawn: named("Section").find((one) => one.args[0] === title)! }).filter((one) => one.component === "Badge").map((one) => one.args[0]);
    expect([under("What it may do"), under("It asks for")]).toEqual([["display", "exec"], ["file_write"]]);
    expect([button("action-fetch"), button("action-wipe")].map(Boolean)).toEqual([true, false]);
    press("action-fetch");
    expect(of("plugin.action")[0].package).toBe(GIT.approved);
    expect(of("plugin.action")[0].generation).toBe(7);
    show({ plugins: seen({ ...edited, state: "running", approved: HASH("x"), asks_for: undefined, would_add: undefined, capabilities: ["file_write"], adds: edited.would_add, actions: [] }) });
    await settle();
    expect([under("What it may do"), button("action-fetch"), !!button("action-wipe"), said().includes("Waiting for your approval")]).toEqual([["file_write"], undefined, true, false]);
  });

  test("the core's own choice of a mod is followed, and the user's after it", async () => {
    await open({ navigation: { page: "plugins", plugin: "off" } });
    expect(selected()).toEqual(["Off One, Disabled"]);
    choose("Bad One");
    expect(selected()).toEqual(["Bad One, Quarantined"]);
    show({ navigation: { page: "plugins", plugin: "git" } });
    await settle();
    expect(selected()).toEqual(["Git Tools, Running"]);
  });

  test("one of another machine says so, and is offered only what can be done from here", async () => {
    const at = "00000000000000a2", far = { ...GIT, generation: 8, plugin: `git@${at}` };
    const machine = (id: string, name: string) => ({ machine: id, name, state: "online", os: "Linux", arch: "arm64" });
    await open({ plugins: seen(far), workspaces: { here: { ...machine("00000000000000a1", "Mac"), state: "here" }, machines: [machine(at, "Tower")], order: [], recent: [], docks: [], recipes: [] } });
    for (const text of ["· Tower", "On Tower", "Can run any command on Tower"]) expect(said()).toContain(text);
    expect([button("mod-reload"), button("mod-copy-path"), last(button("launch-tui"), "disabled")]).toEqual([undefined, undefined, true]);
    press("action-fetch");
    expect(of("plugin.action")).toEqual([{ type: "plugin.action", plugin: far.plugin, package: GIT.approved, action: "fetch" }]);
    show({ desk: { session: `ses_7@${at}` } });
    await settle();
    expect(last(button("launch-tui"), "disabled")).toBe(false);
  });
});

describe("what can be done", () => {
  test("disabling, reverting and rejecting ask first; a refusal is said", async () => {
    await open();
    for (const [name, id, request] of [
      ["Git Tools", "mod-disable", { type: "plugin.disable", which: { plugin: "git" } }], ["Git Tools", "mod-revert", { type: "plugin.revert", plugin: "git", restore_data: false }],
      ["Git Tools", "mod-revert-data", { type: "plugin.revert", plugin: "git", restore_data: true }], ["New Thing", "mod-reject", { type: "plugin.disable", which: { plugin: "new" } }],
    ] as const) {
      choose(name);
      sent.length = 0;
      press(id);
      expect(view.question.is_open()).toBe(true);
      expect(named("ConfirmModal")[0].args[1]).toContain(name);
      expect(sent).toEqual([]);
      core.on(request.type, () => refuse("not_now", "It can't be put away."));
      confirm();
      await settle();
      expect(sent).toEqual([request]);
      expect(toasts.at(-1)).toBe("It can't be put away.");
    }
  });

  test("a refusal goes by its code: what the user declined themselves is not said, whatever its words", async () => {
    await open();
    choose("Git Tools");
    for (const [code, words] of [["declined", "Something went wrong."], ["busy", "You declined."]] as const) {
      core.on("plugin.reload", () => refuse(code, words));
      press("mod-reload");
      await settle();
    }
    expect(toasts).toEqual(["You declined."]);
  });

  test("a yes is for the version it was asked of", async () => {
    await open();
    choose("Git Tools");
    press("mod-disable");
    show({ plugins: seen({ ...GIT, package: HASH("x") }) });
    await settle();
    confirm();
    expect(of("plugin.disable")).toEqual([]);
    expect(toasts.at(-1)).toContain("changed meanwhile");
  });

  test("reload, refresh and the folder are commands of the core's", async () => {
    await open({ desk: { left_tab: "plugins" } });
    choose("Git Tools");
    for (const id of ["mod-reload", "mods-refresh", "mods-reload", "mods-folder"]) {
      press(id);
      await settle();
    }
    expect(changes()).toEqual([{ type: "plugin.reload", which: { plugin: "git" } }, { type: "plugin.check" }, { type: "plugin.reload", which: { all: true } }, { type: "workspace.open", path: FOLDER }, { type: "view.left_tab", tab: "sessions", keep_layout: true }]);
    expect([pages(), ui().ide_open, ui().ide_tab]).toEqual([0, true, "explorer"]);
  });

  test("a card that does more than open its details has that as a button", async () => {
    await open({ plugins: seen({ ...GIT, open: "action:fetch" }, { ...OFF, open: "action:fetch" }, mod("plain", "Plain", { open: "details" })) });
    choose("Git Tools");
    expect(last(button("mod-open"), "tooltip")).toBe("Runs its action: Fetch it all");
    core.on("plugin.open", () => ({ opened: "details", note: "It has not said what that does." }));
    press("mod-open");
    await settle();
    expect([changes(), toasts, pages()]).toEqual([[{ type: "plugin.open", plugin: "git" }], ["It has not said what that does."], 1]);
    core.on("plugin.open", () => ({ opened: "page", tab: "tab_9" }));
    press("mod-open");
    await settle();
    expect(pages()).toBe(0); // the page of its own is under this one
    setUi({ plugins_open: true });
    for (const name of ["Off One", "Plain"]) {
      choose(name);
      expect([name, button("mod-open")]).toEqual([name, undefined]);
    }
  });

  test("a button waits for its answer before it is pressed again", async () => {
    await open();
    choose("Git Tools");
    core.on("plugin.disable", () => LATER);
    const loading = () => last(button("mod-disable"), "loading");
    press("mod-disable");
    confirm();
    confirm();
    await settle();
    expect([of("plugin.disable").length, loading()]).toEqual([1, true]);
    core.finish(core.running("plugin.disable"), { warnings: ["May not stay disabled after restart."] });
    await settle();
    expect([loading(), toasts]).toEqual([false, ["May not stay disabled after restart."]]);
  });

  test("a command that nobody can tell about is said to be that, and is not sent again", async () => {
    await open();
    choose("Git Tools");
    core.on("plugin.reload", () => LATER);
    press("mod-reload");
    await settle();
    core.restart({ store: false });
    link.cut();
    await core.clock.pass(5000);
    await settle();
    expect([of("plugin.reload").length, last(button("mod-reload"), "loading"), toasts]).toEqual([1, false, ["It may have been done or not: look before you do it again."]]);
  });

  test("every button there is sends what the protocol has, and says nothing of its own that failed", async () => {
    const pressed = new Set<string>();
    const everything = [...ITEMS, { ...GIT, plugin: "opens", name: "Opens", open: "url:http://127.0.0.1:8787/" }];
    for (const views of [{ plugins: seen(...everything) }, { plugins: seen(GIT), settings: { plugins_on: false } }, { plugins: seen(GIT), settings: { plugins_paused: true } }, { plugins: {} }]) {
      await open(views);
      for (const name of rows().length > 0 ? rows() : [""]) {
        const ids = () => (setUi({ plugins_open: true }), name && choose(name), draw().filter((one) => ["Button", "IconButton"].includes(one.component) && !last(one, "disabled")).map((one) => one.args[0]));
        for (const id of ids()) {
          ids();
          press(id);
          if (view.question.is_open()) (view.question.close(), confirm());
          await settle(); // (the engine refuses a command that can't be, and that fails here)
        }
      }
      expect(toasts.filter((text) => !/^(Asked|Press Return|Path copied)/.test(text))).toEqual([]);
      for (const { type } of sent) pressed.add(type);
    }
    expect([...pressed].sort()).toEqual([
      "atlas.overview", "plugin.action", "plugin.allow_hide_rows", "plugin.check", "plugin.disable", "plugin.open", "plugin.pause_all", "plugin.reload", "plugin.revert", "plugin.set_enabled", "review_mod", "shell.open", "terminal.send_text", "workspace.open",
    ]);
  });
});

describe("what a mod adds", () => {
  test("its actions run as the mod, those its worker registered too", async () => {
    await open();
    choose("Git Tools");
    press("action-fetch");
    press("action-extra");
    await settle();
    const run = { type: "plugin.action", plugin: "git", package: GIT.approved };
    expect(changes()).toEqual([{ ...run, action: "fetch" }, { ...run, action: "extra" }]);
    expect(toasts).toEqual(["Asked Git Tools: Fetch it all", "Asked Git Tools: Extra one"]);
  });

  test("its pane is live while it runs as approved", async () => {
    await open();
    choose("Git Tools");
    expect(named("ModSlot").map((one) => one.args)).toEqual([["mods-git-main", { mod: "git", pane: "main" }]]);
    for (const running of [[{ id: "git", hash: HASH("x") }], []]) {
      runsNow(...running);
      expect(named("ModSlot")).toEqual([]);
      expect(said()).toContain("It is shown while the mod runs.");
    }
  });

  test("a command pane is typed into a new shell, each word quoted, and the user presses Return", async () => {
    await open();
    choose("Git Tools");
    press("launch-tui");
    press("launch-tui");
    await settle();
    expect(changes()).toEqual([{ type: "shell.open", session: "ses_7", folder: "/w/app" }, { type: "terminal.send_text", tab: "tab_41", text: "lazygit --path 'it'\\''s here'" }]); // and no `submit`
    expect(ui().plugins_open).toBe(false);
    expect(toasts.at(-1)).toContain("Press Return");
  });

  test("a word of a manifest stays one word of the shell", () => {
    for (const word of ["a b", "$(id)", "`id`", "a;b", "A=1", "~", "*", "it's", '"', "\\", ""]) {
      const { stdout } = Bun.spawnSync(["/bin/sh", "-c", `printf '<%s>' ${model.commandLine({ argv: [word, word] })}`]);
      expect(stdout.toString()).toBe(`<${word}><${word}>`);
    }
  });

  test("a word that a terminal would take for a key, as Return is one, is never typed", async () => {
    for (const key of ["\n", "\r", "\x03", "\x1b", "\x7f", "\x9b"]) expect(model.commandLine({ argv: ["echo", `a${key}b`] })).toBe("");
    const pane = (id: string, argv?: string[]) => ({ id, title: id, kind: "terminal", argv }) as const;
    await open({ plugins: seen({ ...GIT, adds: { ...ADDS, panes: [pane("keys", ["echo", "\x03rm x\n"]), pane("none")] } }) });
    expect(["launch-keys", "launch-none"].map((id) => last(button(id), "disabled"))).toEqual([true, true]);
    for (const text of ["Its command has a character that a terminal takes for a key", "It names no command"]) expect(said()).toContain(text);
  });

  test("nothing runs without a session, or of a mod that does not run", async () => {
    await open({ desk: { session: undefined } });
    choose("Git Tools");
    expect(last(button("launch-tui"), "disabled")).toBe(true);
    for (const state of ["disabled", "quarantined", "broken", "paused", "approved"] as const) {
      show({ desk: { session: "ses_7" }, plugins: seen({ ...GIT, state }) });
      await settle();
      expect([state, ...["action-fetch", "launch-tui"].map((id) => last(button(id), "disabled"))]).toEqual([state, true, true]);
    }
  });

  test("its links, events and services are listed", async () => {
    await open();
    choose("Git Tools");
    for (const text of ["[0-9a-f]{40}", "Opens its pane tui", "/pull/", "Runs its action fetch", "tab.*", "Watcher"]) expect(said()).toContain(text);
  });

  test("nothing, and what the core did not say, are two things", async () => {
    await open({ plugins: seen(mod("a", "Adds nothing"), mod("b", "Unknown", { adds: undefined })) });
    choose("Adds nothing");
    expect(said()).toContain("Nothing that its plugin.toml or its worker names.");
    choose("Unknown");
    expect(said()).toContain("Deckhand did not say.");
  });
});

describe("the keyboard", () => {
  const key = (keystroke: string) => draw().flatMap((one) => one.calls).filter((call) => call.name === "on_key_down").forEach((call) => call.args[0]({ keystroke }, cx));

  test("goes to the search when the core or a panel opens the page, and once", async () => {
    for (const [who, opens] of [["the core", () => show({ desk: { left_tab: "plugins" } })], ["a panel", () => setUi({ plugins_open: true })]] as const) {
      await start();
      expect([who, focused]).toEqual([who, undefined]);
      opens();
      await settle();
      expect(focused).toBe(view.search);
      rig.focused = "a filter";
      show({ plugins: seen({ ...GIT, package: HASH("x") }) });
      await settle();
      expect(focused).toBe("a filter");
    }
  });

  test("goes to the page itself while there is no search, which is where its keys are heard", async () => {
    await open({ plugins: {} });
    expect(focused).toBe(view.keys);
    const [heard] = draw().filter((one) => one.calls.some((call) => call.name === "on_key_down"));
    expect(all({ drawn: heard }).filter((one) => last(one, "track_focus") === view.keys)).toHaveLength(1);
  });

  test("goes to it again the next time, and not to one that was closed at once", async () => {
    await open();
    setUi({ plugins_open: false });
    rig.focused = "the terminal";
    setUi({ plugins_open: true });
    draw();
    setUi({ plugins_open: false });
    await settle();
    expect(focused).toBe("the terminal");
    setUi({ plugins_open: true });
    await settle();
    expect(focused).toBe(view.search);
  });

  test("Escape closes the page whoever opened it, but not under a question", async () => {
    await open({ desk: { left_tab: "plugins" } });
    setUi({ plugins_open: true });
    choose("Git Tools");
    press("mod-disable");
    key("escape");
    expect(ui().plugins_open).toBe(true);
    view.question.close();
    key("a");
    expect(ui().plugins_open).toBe(true);
    key("escape");
    await settle();
    expect([ui().plugins_open, of("view.left_tab").length, pages()]).toEqual([false, 1, 0]);
  });
});

describe("the window goes on to something else", () => {
  /** What each does to the store. */
  const ELSEWHERE: Record<string, () => void> = {
    "Show Jobs": () => show({ desk: { left_tab: "jobs" } }),
    "All Jobs": () => show({ desk: { left_tab: "all_jobs" } }),
    Services: () => show({ desk: { left_tab: "services" } }),
    "Toggle Atlas": () => show({ desk: { atlas_open: true } }),
    "a page of Atlas's": () => show({ navigation: { focus: "atlas:inbox" } }),
    "a new job": () => show({ navigation: { focus: "jobs:new" } }),
    "a part of Settings": () => show({ navigation: { focus: "settings_tools" } }),
    "Settings, by a panel": () => setUi({ settings_open: true }),
    "Jobs, by a panel": () => setUi({ jobs_open: true }),
    "Atlas, by a panel": () => setUi({ atlas_open: true }),
  };
  test("another page closes one that a panel opened, and its question", async () => {
    for (const [name, goes] of Object.entries(ELSEWHERE)) {
      await open();
      choose("Git Tools");
      press("mod-disable");
      const over = new State("OverlayState", []); // what was opened there
      over.open();
      goes();
      await settle();
      expect([name, view.question.is_open(), over.is_open()]).toEqual([name, false, true]);
      expect(ui().plugins_open).toBe(false);
      expect(shown).toHaveLength(1);
      // and it can be opened over that again
      setUi({ plugins_open: true });
      await settle();
      expect([pages(), ui().plugins_open]).toEqual([1, true]);
    }
  });

  test("the core's own column going back to the sessions closes it too", async () => {
    await open({ desk: { left_tab: "plugins" } });
    show({ desk: { left_tab: "sessions" } });
    await settle();
    expect(pages()).toBe(0);
  });

  test("a page that the core opened stays the core's, without its question", async () => {
    await open({ desk: { left_tab: "plugins" } });
    choose("Git Tools");
    press("mod-disable");
    show({ desk: { atlas_open: true } });
    await settle();
    expect([view.question.is_open(), of("view.left_tab")]).toEqual([false, []]);
  });

  test("what is no other page leaves it open", async () => {
    await start({ desk: { atlas_open: true } });
    setUi({ jobs_open: true });
    setUi({ plugins_open: true });
    choose("Git Tools");
    press("mod-disable");
    for (const goes of [() => show({ desk: { left_tab: "plugins" } }), () => show({ navigation: { focus: "palette" } }), () => show({ desk: { atlas_open: false } }), () => setUi({ jobs_open: false }), () => show({ desk: { session: "ses_9" } })]) {
      goes();
      await settle();
      expect([ui().plugins_open, view.question.is_open()]).toEqual([true, true]);
    }
  });
});

describe("answers that come late", () => {
  const overview = (plugins_folder: string) => ({ proposals: 0, drafts: 0, plugins_waiting: 0, jobs_unread: 0, memory_indexing: false, memory_texts: 0, memory_bytes: 0, asks_again: false, plugins_folder });

  test("draw the page they are for, though a hook of the store opened it", async () => {
    await start({ plugins: undefined });
    for (const type of ["plugin.list", "atlas.overview"] as const) core.on(type, () => LATER);
    show({ desk: { left_tab: "plugins" } });
    await settle();
    const has = (id: string) => shown.some((one) => one.args[0] === id);
    expect([has("mods-page"), has("mods-folder")]).toEqual([true, false]);
    core.finish(core.running("plugin.list"), refuse("busy", "It is busy."));
    core.finish(core.running("atlas.overview"), overview(FOLDER));
    await settle(); // and nothing here draws it, nor does the store change
    expect([has("mods-folder"), has("The mods could not be read")]).toEqual([true, true]);
  });

  test("an older answer never takes the place of a newer one, nor one of an earlier visit", async () => {
    await start();
    core.on("atlas.overview", () => LATER);
    const visit = async (opened: boolean) => (setUi({ plugins_open: opened }), await settle());
    await visit(true);
    await visit(false);
    await visit(true);
    offline();
    offline("connected"); // read again, on the same visit
    await settle();
    const [earlier, older, newer] = core.runningAll("atlas.overview");
    core.finish(earlier, overview("/earlier"));
    await settle();
    expect(button("mods-folder")).toBeUndefined();
    core.finish(newer, overview("/newer"));
    core.finish(older, overview("/older"));
    await settle();
    expect(said()).toContain("/newer/");
    expect(said()).not.toContain("/older/");
  });

  test("one of an earlier visit does not close the page, nor take its keyboard", async () => {
    await open();
    choose("Git Tools");
    core.on("workspace.open", () => LATER);
    press("mods-folder");
    await settle();
    setUi({ plugins_open: false });
    setUi({ plugins_open: true });
    await settle();
    rig.focused = "a filter";
    core.finish(core.running("workspace.open"), { session: "ses_8" });
    await settle();
    expect([pages(), ui().ide_open, focused]).toEqual([1, undefined, "a filter"]);
  });

  test("a shell that opened after the page was closed and opened again gets its command, and leaves the page", async () => {
    await open();
    choose("Git Tools");
    core.on("shell.open", () => LATER);
    press("launch-tui");
    choose("Bad One");
    await settle();
    setUi({ plugins_open: false });
    setUi({ plugins_open: true });
    core.finish(core.running("shell.open"), { tab: "tab_41", session: "ses_7" });
    await settle();
    expect(of("terminal.send_text")).toHaveLength(1);
    expect(ui().plugins_open).toBe(true);
  });
});


describe("exactly the version on screen", () => {
  const click = (id: string) => last(button(id), "on_click");
  test("a retained click cannot review, open, run or switch a replacement package", async () => {
    const one = { ...UPDATE, adds: ADDS, open: "action:fetch", can_revert: true };
    await open({ plugins: seen(one) });
    const old = ["mod-review", "mod-open", "mod-reload", "action-fetch", "launch-tui", "mod-disable", "mod-revert", "mods-pause", "mods-hide-rows"].map(click);
    show({ plugins: seen({ ...one, package: HASH("w") }) });
    await settle();
    for (const go of old) go({}, cx);
    expect([changes(), view.question.is_open()]).toEqual([[], false]);
    press("mods-pause");
    press("mods-hide-rows");
    expect(changes()).toEqual([{ type: "plugin.pause_all", paused: true }, { type: "plugin.allow_hide_rows", on: true }]);
  });

  test("review is the window's own gesture and still needs permission", async () => {
    await open({ plugins: seen(NEW) });
    const review = click("mod-review");
    show({ actions: { can: CAN.filter((name) => name !== "plugin.approve") } });
    await settle();
    review({}, cx);
    expect([last(button("mod-review"), "disabled"), changes()]).toEqual([true, []]);
  });

  test("a replacement confirmation, a revoked action or a lost connection is not authority", async () => {
    await open();
    choose("Git Tools");
    press("mod-revert");
    const yes = last(named("ConfirmModal")[0], "on_confirm");
    press("mod-disable");
    yes();
    const launch = click("launch-tui");
    show({ actions: { can: CAN.filter((one) => !["terminal.send_text", "plugin.disable"].includes(one)) } });
    await settle();
    confirm();
    launch({}, cx);
    expect(last(button("launch-tui"), "disabled")).toBe(true);
    const run = click("action-fetch");
    offline();
    run({}, cx);
    expect(changes()).toEqual([]);
  });

  test("a late Open does not leave the next selection; an obsolete shell cannot receive text", async () => {
    await open({ plugins: seen({ ...GIT, open: "action:fetch" }, OFF) });
    choose("Git Tools");
    core.on("plugin.open", () => LATER);
    core.on("shell.open", () => LATER);
    press("mod-open");
    press("launch-tui");
    await settle();
    choose("Off One");
    show({ plugins: seen({ ...GIT, approved: HASH("v") }, OFF) });
    await settle();
    core.finish(core.running("plugin.open"), { opened: "page", tab: "tab_5" });
    core.finish(core.running("shell.open"), { tab: "tab_41", session: "ses_7" });
    await settle();
    expect([selected(), of("terminal.send_text")]).toEqual([["Off One, Disabled"], []]);
  });

  test("private plugin data never supplies the page or another plugin's pane", async () => {
    const plugins = seen(GIT, OFF);
    Object.assign(plugins.git.data, { private: "private-a" });
    Object.assign(plugins.off.data, { private: "private-b" });
    await open({ plugins });
    runsNow({ id: OFF.plugin, hash: GIT.approved! });
    for (const name of rows()) {
      choose(name);
      expect(said()).not.toMatch(/private-[ab]/);
      expect(named("ModSlot")).toEqual([]);
    }
  });
});
