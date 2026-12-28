// The dialogs over the work, but for what is in the machines' (machines.test.ts). (What they are drawn on: modals_core.ts.)
import { beforeEach, describe, expect, test } from "bun:test";
import { readdirSync } from "node:fs";
import { lint } from "../../../scripts/check-ui-kit.mjs";
import { all, last, ROOT, STATES } from "./load";
import {
  agent, at, BOX, button, cards, change, checkout, click, conversation, core, cx, draw, escape, flags, focus, FOCUS, forget, groupOf, ICONS, LATER, messageTo, MINI, Modals, named, nothings, NOW, OFF, ON, open, opened, own, PAGES, panel, pick,
  press, pressable, ran, read, redraws, refusalOf, refuse, rows, sent, session, sessionRefusal, settled, setUi, show, spanOf, store, submit, tab, takersOf, texts, toasts, top, TREE, until, WIDTHS,
} from "./modals_core";

const TITLES = [["projects", "Projects"], ["chats", "Chats"], ["machines", "Machines"], ["fleet", "Fleet"], ["usage", "Usage"], ["notifications", "Notifications"]];
/** The same of each dialog, and a failure says of which. */
const every = (dialogs: string[][], check: (name: string, title: string) => Promise<void>) => async () => {
  for (const [name, title] of dialogs) {
    await check(name, title).catch((error) => {
      error.message = `${name}: ${error.message}`;
      throw error;
    });
  }
};
const files = readdirSync(`${ROOT}panels/modals`).filter((file) => file.endsWith(".js"));

test("the panel is over the work, before the pages that cover it, and its scripts keep to the kit", () => {
  expect(JSON.parse(read("panels/modals/panel.json"))).toEqual({ slot: "overlays", order: 25 });
  expect(files.length).toBeGreaterThanOrEqual(6);
  for (const file of files) {
    const source = read(`panels/modals/${file}`);
    expect([file, lint(source, file)]).toEqual([file, []]);
    expect([file, source.includes("kit-lint-allow"), /\.close\(\)/.test(source)]).toEqual([file, false, false]);
    expect([file, /type: "\w+"/.test(source.replaceAll('type: "ui"', ""))]).toEqual([file, false]); // (the old core's)
  }
});

test("no panel's handler is written to answer with a command's promise", () => {
  for (const name of ["sidebar", "dry_dock", "modals", "status_bar", "update_bar"]) {
    for (const file of readdirSync(`${ROOT}panels/${name}`).filter((file) => file.endsWith(".js"))) {
      expect([name, file, [...read(`panels/${name}/${file}`).matchAll(/=> (send|command|copied|startIn|lookAt|cx\.spawn)\(.*/g)].map(([line]) => line)]).toEqual([name, file, []]);
    }
  }
});

// ---- opening and closing ----

test("closed, it is not drawn, and no change of the core's draws the panel", every(TITLES, async (name, title) => {
  await show();
  const still = async () => {
    const before = redraws;
    await change((v) => {
      v.sessions.ses_1.title += "!";
      for (const map of ["history", "tabs", "agents"]) delete v[map][Object.keys(v[map])[0]];
      v.projects.prj_1.name += "!";
      v.notifications.unread++;
      v.notifications.rows.pop();
      v.usage.rows.pop();
      v.attention.rows.pop();
      v.start.everywhere.pop();
    });
    setUi({ palette_open: !store.getState().ui.palette_open });
    expect([redraws - before, draw().map(({ component }) => component)]).toEqual([0, ["Stack"]]);
  };
  await still();
  setUi({ [`${name}_open`]: true });
  await escape();
  await still(); // and after it was open
  expect(sent.filter(({ type }) => type !== "worktree.list")).toEqual([]);
}));

test("a field of ui opens it, and Escape takes the field back", every(TITLES, async (name, title) => {
  await show();
  setUi({ [`${name}_open`]: true });
  expect([open(), named("FormSheet").length]).toEqual([[title], 0]);
  expect(top().args[0].args).toEqual(["modal"]);
  await escape();
  expect([open(), flags(), sent.filter(({ type }) => type === "view.focus")]).toEqual([[], [], []]);
  setUi({ [`${name}_open`]: true });
  expect(open()).toEqual([title]);
  setUi({ [`${name}_open`]: null }); // by somebody else
  expect(open()).toEqual([]);
}));

test("is made as the others are: from edge to edge, one bar at its top with the way out, and no footer", every(TITLES, async (name, title) => {
  await opened(name);
  const modal = top();
  expect(modal.calls.map((call) => call.name)).toContain("frameless");
  expect(modal.calls.filter((call) => /^(submit_label|footer_action|description|height)$/.test(call.name))).toEqual([]);
  expect(Object.values(WIDTHS)).toContain(last(modal, "width"));
  const bars = named("Row").filter((one) => last(one, "inset") === "lg" && all({ drawn: one }).some(({ component, args }) => component === "IconButton" && args[1] === "close"));
  const parts = bars.map((bar) => all({ drawn: bar }).filter(({ component }) => ["Icon", "Text", "IconButton"].includes(component)).map((one) => (one.component === "Text" ? last(one, "size") : one.component)));
  expect(parts.map((all) => [all.slice(0, 2), all.at(-1)])).toEqual([[["Icon", "lg"], "IconButton"]]);
  expect(named("HeaderBar").length).toBe(1); // it has the line under it
  await press(`${name}-close`);
  expect([open(), flags()]).toEqual([[], []]);
}));

test("the core's focus opens it, however it is written, and gets it back once", every(TITLES, async (name, title) => {
  await show();
  for (let turn = 0; turn < 2; turn++) {
    await focus(FOCUS[name]);
    expect(open()).toEqual([title]);
    forget();
    await escape();
    expect([open(), sent]).toEqual([[], [{ type: "view.focus", widget: "" }]]);
    // asked for by a click before the core has told of it
    setUi({ [`${name}_open`]: true });
    expect(open()).toEqual([title]);
    await focus("");
    expect(open()).toEqual([title]);
    setUi({ [`${name}_open`]: null });
    expect(open()).toEqual([]);
  }
}));

test("it is open from the start when it was asked for before, also before the core said anything", every(TITLES, async (name, title) => {
  await show((v) => (v.navigation.focus = FOCUS[name]));
  expect(open()).toEqual([title]);
  await show(null, { [`${name}_open`]: true });
  expect(open()).toEqual([title]);
}));

test("no two controls share an id, no two a state, and every icon is in the window", every(TITLES, async (name, title) => {
  await opened(name);
  const drawn = draw();
  const ids = drawn.filter((one) => ["Button", "IconButton", "SegmentedControl", "ScrollArea", "ListDetailShell"].includes(one.component)).map((one) => one.args[0]);
  expect(ids.filter((id, i) => ids.indexOf(id) !== i)).toEqual([]);
  const states = drawn.flatMap((one) => one.args).filter((given) => STATES.includes(given?.kind));
  expect(states.filter((one, i) => states.indexOf(one) !== i)).toEqual([]);
  const icons = drawn.flatMap((one) => (one.component === "Icon" ? [one.args[0]] : one.component === "IconButton" ? [one.args[1]] : one.calls.filter((call) => call.name === "icon").map(({ args }) => args[0])));
  expect(icons.length).toBeGreaterThan(0);
  expect(icons.filter((icon) => !ICONS.has(icon))).toEqual([]);
  expect(sent).toEqual([]); // drawing does nothing but draw
}));

// (the core of the tests refuses what the protocol doesn't have, and `settled` fails then)
test("whatever is pressed answers with nothing, and asks the core only for what it knows", every(TITLES, async (name, title) => {
  await opened(name);
  const count = draw().filter(pressable).length;
  expect(count).toBeGreaterThan(1);
  const labels = () => draw().filter(pressable).map((one) => one.args[0] ?? last(one, "label")).join();
  const all = labels();
  for (let i = 0; i < count; i++) {
    last(draw().filter(pressable)[i], "on_click")({}, cx);
    await settled();
    if (labels() !== all) await opened(name); // it was left, or shows something else
  }
  for (const { args } of named("SegmentedControl")) for (let i = 0; i < args[1].length; i++) await pick(args[0], i);
  await opened(name);
  if (last(top(), "on_submit") && last(top(), "submit_disabled") !== true) await submit(); // Enter
}));

test("before the core said anything it says that, claims no emptiness and has nothing to press but the way out", every(TITLES, async (name, title) => {
  await opened(name, null);
  expect(nothings()).toEqual([name === "machines" ? "Loading machines…" : "Not read yet"]);
  const ways = draw().filter(pressable).map((one) => one.args[0] ?? last(one, "label"));
  expect(ways.filter((id) => ![`${name}-close`, "usage-refresh", "Add project…"].includes(id))).toEqual([]);
  expect([rows().filter((label) => label !== "Add project…"), sent]).toEqual([[], []]);
}));

test("without a link it shows what it last had, says so, and nothing in it can be sent", every(TITLES, async (name, title) => {
  await opened(name);
  const before = rows();
  setUi(OFF);
  await settled();
  expect(texts()).toContain("Not connected: this is how it was.");
  // what it shows is still there; where the Explorer or Settings are the window's own, they open
  expect(named("SettingsGroup").length).toBeGreaterThan(0);
  for (let i = 0; i < draw().filter(pressable).length; i++) {
    const one = draw().filter(pressable)[i];
    if (one.args[0] === `${name}-close`) continue;
    last(one, "on_click")({}, cx);
    await settled();
    if (open().length === 0) setUi({ [`${name}_open`]: true });
  }
  expect([sent, toasts]).toEqual([[], []]);
  if (last(top(), "on_submit")) expect(last(top(), "submit_disabled")).toBe(true);
  setUi({ ...ON, [`${name}_open`]: null });
  await settled();
  setUi({ [`${name}_open`]: true });
  await settled();
  expect([open(), rows()]).toEqual([[title], before]);
}));

test("what is done from one is done after its focus is given back, and the session on screen stays until then", async () => {
  await show();
  await focus("fleet");
  await click("Go to Fix login, Claude Code");
  expect(sent).toEqual([{ type: "view.focus", widget: "" }, { type: "session.focus", session: "ses_2" }]);
  expect(open()).toEqual([]);
});

test("what the core refuses is said in its own words, and what the user declined is not said", async () => {
  await opened("fleet");
  core.on("session.mark_all_read", () => refuse("busy", "It is at work."));
  await press("fleet-read-all");
  core.on("session.mark_all_read", () => refuse("declined", "You said no."));
  await press("fleet-read-all");
  expect([toasts, open()]).toEqual([["It is at work."], ["Fleet"]]);
});

test("what this window may not send cannot be pressed", async () => {
  const can = (...types: string[]) => (v: any) => (v.actions = { can: types });
  for (const [name, id] of [["fleet", "fleet-read-all"], ["fleet", "fleet-next"], ["usage", "usage-refresh"], ["notifications", "notices-clear"], ["notifications", "notices-read-all"], ["chats", "chats-new"], ["chats", "chats-hide-ses_4"], ["projects", "projects-remove"], ["projects", "projects-new"]]) {
    await opened(name, can("session.focus"));
    expect([id, pressable(button(id))]).toEqual([id, false]);
  }
});

// ---- the projects ----

describe("the projects", () => {
  const listed = () => named("ListDetailShell")[0].calls.filter(({ name }) => name === "row").map(({ args }) => args[0].drawn).filter(({ component }) => component === "Row").map((row) => last(row, "label")).filter((label) => label && label !== "Add project…");
  const heading = () => named("Text").find((one) => last(one, "size") === "lg")?.args[0];
  const search = async (text: string) => (panel.pages.projects.search.set_value(text), await settled());
  const [server, far] = [at("prj_6"), at("prj_7", MINI)];
  beforeEach(() => opened("projects"));

  test("are all listed, by a search and a scope", async () => {
    expect(listed()).toEqual(["website", "deckhand", "far", "server"]);
    expect(texts()).toContain("main · 3 changed · ↑2 ↓1");
    expect(texts()).toContain("next"); // it was asked for as this opened
    await pick("projects-scope", 1);
    expect(listed()).toEqual(["website"]);
    await pick("projects-scope", 2);
    expect(listed()).toEqual(["far", "server"]);
    await pick("projects-scope", 0);
    await search("me/deck");
    expect([listed(), heading()]).toEqual([["deckhand"], "deckhand"]);
    await search("nothing");
    expect([listed(), nothings(), last(top(), "submit_disabled")]).toEqual([[], ["No matching projects"], true]);
    await press("projects-close"); // there is a way out of that too
    await opened("projects", (v) => ((v.projects = {}), (v.sessions = {})));
    expect(nothings()).toEqual(["No projects yet"]);
    const unread = () => texts().includes("Its sessions are not read yet.");
    await opened("projects", (v) => delete v.history);
    expect(unread()).toBe(true);
    await opened("projects");
    expect(unread()).toBe(false);
  });

  test("are in the core's own order, which knows every saved session", async () => {
    await change((v) => ((v.workspaces.order = ["prj_1", server, "prj_2", far]), delete v.projects.prj_2.pinned));
    expect(listed()).toEqual(["deckhand", "server", "website", "far"]);
    // a hidden one isn't there, nor a temporary one that nothing runs in, until it is searched for
    await change((v) => ((v.projects.prj_2.hidden = true), (v.projects[far].temporary = true), (v.sessions = {})));
    expect(listed()).toEqual(["deckhand", "server"]);
    await search("far");
    expect(listed()).toEqual(["far"]);
  });

  test("Show more reaches saved session nine and resets when choosing another project", async () => {
    await change((v) => {
      v.history = {};
      for (let n = 1; n <= 9; n++) v.history[`conv_${n}`] = conversation(n, `Saved ${n}`, { project: "prj_1", changed: NOW - n });
    });
    const ninth = "Resume Saved 9, pi";
    expect(rows()).not.toContain(ninth);
    await press("projects-more-saved");
    expect(rows()).toContain(ninth);
    await click("website");
    await click("deckhand");
    expect(rows()).not.toContain(ninth);
    await press("projects-more-saved");
    await click(ninth);
    expect(sent.at(-1)).toEqual({ type: "session.open", conversation: "conv_9", project: "prj_1" });
  });

  test("the one that is chosen is selected, not opened: its folder, worktrees and sessions are shown", async () => {
    expect(heading()).toBe("deckhand");
    await click("website");
    expect(sent).toEqual([{ type: "project.select", project: "prj_2" }, { type: "worktree.list", path: "/me/website" }]);
    expect([open(), heading()]).toEqual([["Projects"], "website"]);
    expect(texts()).toEqual(expect.arrayContaining(["/me/website", "next"]));
    expect(rows()).toContain("Focus Fix login, Claude Code");
    await click("deckhand");
    expect(rows()).toEqual(expect.arrayContaining(["Browse feat/x", "Focus Session 1, pi", "Resume Old work, pi"]));
    expect(rows()).not.toContain("Resume Lost work, pi"); // its file is gone
    // what the core tells of the one on screen by itself is newer than what was asked for
    await change((v) => (v.file_tree = { ...TREE, checkouts: [checkout("/me/deckhand", "topic")] }));
    expect([texts().filter((text) => text === "topic").length > 0, rows().includes("Browse feat/x")]).toEqual([true, false]);
    await click("Focus Session 1, pi");
    expect([sent.at(-1), open()]).toEqual([{ type: "session.focus", session: "ses_1" }, []]);
    await opened("projects");
    await click("Resume Old work, pi");
    expect([sent, open()]).toEqual([[{ type: "session.open", conversation: "conv_1", project: "prj_1" }], []]);
  });

  test("each opens in the IDE in its own folder, and a worktree in its own", async () => {
    for (const [does, ui] of [
      [() => press("projects-ide"), { ide_root: "/me/deckhand" }],
      [() => click("Browse feat/x"), { ide_root: "/me/wt/x" }],
    ] as const) {
      setUi({ projects_open: true });
      await settled();
      await does();
      expect(store.getState().ui).toEqual({ ide_open: true, ide_tab: "explorer", ...ui });
    }
    expect(sent.filter(({ type }) => type === "file_tree.set_root")).toEqual([{ type: "file_tree.set_root", path: "/me/wt/x", base: "/me/deckhand" }]);
  });

  test("a session starts there: with the picker, with an agent at once, in a worktree, on another machine", async () => {
    for (const does of [submit, () => press("projects-new")]) {
      await opened("projects");
      await does();
      expect([sent, store.getState().ui]).toEqual([[{ type: "project.select", project: "prj_1" }], { new_menu_open: true }]);
    }
    await opened("projects");
    core.on("project.select", () => refuse("not_found", "It is gone."));
    await submit();
    expect([toasts, store.getState().ui]).toEqual([["It is gone."], {}]); // the form isn't for another one
    const starting = async (does: () => Promise<void>, project = "prj_1") => {
      await opened("projects");
      panel.pages.projects.chosen = project;
      await does();
      expect(open()).toEqual([]);
      return sent.at(-1);
    };
    expect(button("projects-start-codex")).toBeUndefined(); // it is not installed
    const there = { kind: "session", project: server };
    expect(await starting(() => press("projects-start-pi"))).toEqual({ type: "agent.start", harness: "pi", place: { kind: "session", project: "prj_1" } });
    expect(await starting(() => press("projects-start-claude"))).toEqual({ type: "agent.start", harness: "claude", place: { kind: "session", project: "prj_1" } });
    expect(await starting(() => press("projects-work-/me/wt/x"))).toEqual({ type: "worktree.session", project: "prj_1", path: "/me/wt/x", harness: "pi" });
    expect(await starting(() => press("projects-start-claude"), server)).toEqual({ type: "agent.start", harness: "claude", place: there, launch_revision: "rev-1" });
    expect(await starting(submit, server)).toEqual({ type: "agent.start", harness: "pi", place: there, launch_revision: "rev-1" });
    await opened("projects");
    panel.pages.projects.chosen = far; // its machine is off
    expect([last(top(), "submit_disabled"), pressable(button("projects-new")), pressable(button("projects-start-pi")), button("projects-ide")]).toEqual([true, false, false, undefined]);
  });

  test("on a machine without an agent a session opens too: it is the way to a shell there", async () => {
    for (const does of [submit, () => press("projects-new")]) {
      await opened("projects", (v) => (v.start.machines[0].rows = []));
      panel.pages.projects.chosen = server;
      expect([last(top(), "submit_disabled"), pressable(button("projects-new")), button("projects-start-pi")]).toEqual([false, true, undefined]);
      await does();
      expect(sent.at(-1)).toEqual({ type: "agent.start", harness: "pi", place: { kind: "session", project: server }, launch_revision: "rev-1" });
    }
  });

  test("pin, rename, remove, forget, and to add one: it stays open for each", async () => {
    await change((v) => (v.projects.prj_2.missing = true));
    for (const id of ["projects-pin-prj_1", "projects-pin-prj_2", "projects-remove", "projects-forget"]) await press(id);
    expect(sent).toEqual([
      { type: "session.pin", what: { kind: "project", project: "prj_1" }, pinned: true }, { type: "session.pin", what: { kind: "project", project: "prj_2" }, pinned: false },
      { type: "session.hide", what: { kind: "project", project: "prj_1" }, hidden: true }, { type: "project.forget_missing", which: { all: true } },
    ]);
    forget();
    await press("projects-rename");
    panel.pages.projects.prompt.field.set_value("Desk");
    await submit();
    await click("Add project…");
    expect(open()).toEqual(["Projects", "Add project"]);
    await click("Choose notes");
    expect([sent, open()]).toEqual([[{ type: "project.rename", project: "prj_1", name: "Desk" }, { type: "project.add", what: { kind: "folder", folder: "/me/notes" } }], ["Projects"]]);
    // or in the Mac's own chooser
    await click("Add project…");
    own.folder = "/me/other";
    await press("prompt-browse");
    expect([sent.at(-1), open()]).toEqual([{ type: "project.add", what: { kind: "folder", folder: "/me/other" } }, ["Projects"]]);
    await change((v) => ((v.projects.prj_2.missing = false), (v.actions = { can: ["project.rename"] })));
    expect([button("projects-forget"), rows().includes("Add project…")]).toEqual([undefined, false]);
  });

  test("what is refused stays in its field with the reason under it, until it is typed anew; and once is once", async () => {
    core.on("project.rename", () => refuse("bad_name", "That name is too long."));
    await press("projects-rename");
    const { prompt } = panel.pages.projects;
    prompt.field.set_value("Too long");
    prompt.submit(cx);
    await submit();
    expect([sent.length, open(), texts().includes("That name is too long."), prompt.field.value(), toasts]).toEqual([1, ["Projects", "Rename project"], true, "Too long", []]);
    prompt.field.set_value("Desk");
    expect(texts()).not.toContain("That name is too long.");
    // what was typed while it was on its way is still to be sent
    core.on("project.rename", () => LATER);
    await submit();
    prompt.field.set_value("Desk 2");
    core.finish(core.running("project.rename"), {});
    await settled();
    expect([open(), prompt.field.value()]).toEqual([["Projects", "Rename project"], "Desk 2"]);
    // and an answer that comes after it was left does nothing to the next
    await submit();
    prompt.modal.dismiss();
    await settled();
    await press("projects-rename");
    core.finish(core.running("project.rename"), refuse("busy", "Later."));
    await settled();
    expect([open(), prompt.field.value(), texts().includes("Later."), toasts]).toEqual([["Projects", "Rename project"], "deckhand", false, ["Later."]]);
  });

  test("what asks for a folder goes with the dialog, and is not a part of it", async () => {
    await click("Add project…");
    const modal = named("FormModal").find((one) => one.args[1] === "Projects")!;
    expect(all({ drawn: modal }).filter(({ component }) => component === "FormModal")).toHaveLength(1);
    setUi({ projects_open: null });
    expect([open(), panel.pages.projects.prompt.modal.is_open()]).toEqual([[], false]);
  });

  test("closed, it asks git for no more, and what comes late draws nothing", async () => {
    await show();
    core.on("worktree.list", () => LATER);
    setUi({ projects_open: true });
    await settled();
    await escape();
    core.finish(core.running("worktree.list"), { root: "/me/website", loading: true, worktrees: [checkout("/me/website", "late")], branches: [] } as any);
    await settled();
    expect([sent.filter(({ type }) => type === "worktree.list").length, panel.pages.projects.git.size]).toEqual([1, 0]);
  });

  test("while git still runs it is asked again, with a wait; nothing is asked of a folder without one, nor of another machine", async () => {
    await show((v) => (v.projects.prj_1.repository = false));
    let times = 0;
    core.on("worktree.list", ({ path }) => ({ root: path, loading: ++times < 3, worktrees: times < 3 ? [] : [checkout("/me/website", "done")], branches: [] }) as any);
    setUi({ projects_open: true });
    await settled();
    expect([sent.map(({ path }) => path), texts().includes("done")]).toEqual([["/me/website", "/me/website", "/me/website"], true]);
  });
});

test("Projects schedules worktree loading from render via cx.timer.after, not from the store hook", async () => {
  await show();
  setUi({ projects_open: true });
  // Before render(), nothing was sent from the store follow() callback
  expect(sent).toEqual([]);
  await settled();
  expect(sent.some((cmd) => cmd.type === "worktree.list")).toBe(true);
  // and before there are any projects, it waits for them
  await opened("projects", null);
  await change((v) => Object.assign(v, { projects: { prj_2: { project: "prj_2", name: "website", folder: "/me/website", repository: true, temporary: false, mark: "quiet", unseen: false, missing: false, hidden: false } } }));
  expect(sent).toEqual([{ type: "worktree.list", path: "/me/website" }]);
});

// ---- the chats ----

describe("the chats", () => {
  const search = async (text: string) => (panel.pages.chats.search.set_value(text), await settled());
  beforeEach(() => opened("chats"));

  test("are the open and the saved ones, and only chats", async () => {
    expect(rows()).toEqual(["Focus What is Odin, Claude Code", "Focus Rename me, pi", "Resume A question, pi", "Resume A record, Claude Code"]);
    expect(texts()).toContain("pi · 1h");
    await search("RECORD");
    expect(rows()).toEqual(["Resume A record, Claude Code"]);
    await search("none of them");
    expect([rows(), nothings(), last(top(), "submit_disabled")]).toEqual([[], ["No chat matches “none of them”"], true]);
    await opened("chats", (v) => ((v.sessions = {}), (v.history = {})));
    expect(nothings()).toEqual(["No chats yet"]);
  });

  test("a new one, one to go to and one to resume: each closes the dialog", async () => {
    const chat = { type: "agent.start", place: { kind: "session" } };
    for (const [does, request] of [
      [() => press("chats-new"), { ...chat, harness: "pi" }],
      [() => press("chats-start-claude"), { ...chat, harness: "claude" }],
      [() => press("chats-go-ses_5"), { type: "session.focus", session: "ses_5" }],
      [() => click("Focus What is Odin, Claude Code"), { type: "session.focus", session: "ses_4" }],
      [() => press("chats-go-conv_3"), { type: "session.open", conversation: "conv_3" }],
      [() => click("Resume A record, Claude Code"), { type: "session.open", conversation: "conv_4" }],
      [async () => (await search("question"), await submit()), { type: "session.open", conversation: "conv_3" }],
    ] as const) {
      await opened("chats");
      await does();
      expect([sent, open(), flags()]).toEqual([[request], [], []]);
    }
    await opened("chats", (v) => (v.start.last = "claude")); // the one that was started last
    await press("chats-new");
    expect(sent).toEqual([{ ...chat, harness: "claude" }]);
    await opened("chats", (v) => v.start.everywhere.forEach((one: any) => (one.state = "missing")));
    expect([pressable(button("chats-new")), button("chats-start-claude")]).toEqual([false, undefined]);
  });

  test("rename and hide keep it open; only what has a name to change has the first", async () => {
    const renamed = async (id: string, name: string) => {
      await press(id);
      panel.pages.chats.prompt.field.set_value(name);
      await submit();
    };
    await renamed("chats-rename-conv_5", "One").catch(() => renamed("chats-rename-ses_5", "One"));
    await renamed("chats-rename-conv_4", "Three");
    expect(button("chats-rename-ses_4")).toBeUndefined(); // there is no conversation yet
    await press("chats-hide-ses_4");
    await press("chats-hide-conv_4");
    expect(sent).toEqual([
      { type: "conversation.rename", conversation: "conv_5", title: "One" }, { type: "conversation.rename", conversation: "conv_4", title: "Three" },
      { type: "session.hide", what: { kind: "session", session: "ses_4" }, hidden: true }, { type: "session.hide", what: { kind: "conversation", conversation: "conv_4" }, hidden: true },
    ]);
    expect(open()).toEqual(["Chats"]);
    await change((v) => ((v.sessions.ses_4.hidden = true), (v.history.conv_4.hidden = true)));
    expect(rows()).toEqual(["Focus Rename me, pi", "Resume A question, pi"]);
  });

  test("a long list comes in parts, and a search begins it anew", async () => {
    await change((v) => (v.history = Object.fromEntries(Array.from({ length: 50 }, (_, i) => [`conv_${100 + i}`, conversation(100 + i, `Chat ${i}`)]))));
    const saved = () => rows().filter((label) => label?.startsWith("Resume")).length;
    expect([saved(), last(button("chats-more"), "label")]).toEqual([40, "Show more (10)"]);
    await press("chats-more");
    expect([saved(), button("chats-more")]).toEqual([50, undefined]);
    await search("chat");
    expect(saved()).toBe(40);
  });
});

// ---- the Fleet ----

describe("the Fleet", () => {
  beforeEach(() => opened("fleet"));

  test("has every session of every machine once, by how much it needs the user", async () => {
    expect(cards()).toEqual(["Needs you · 1", "Waiting · 1", "Errors · 1", "Working · 1", "Idle · 3"]);
    expect(named("Badge").map((one) => one.args[0])).toEqual(["7", "1 needs you", "1 waiting", "1 error", "1 working", "3 idle"]);
    expect(rows().filter((label) => label.startsWith("Go to"))).toHaveLength(7); // not Atlas's own
    expect(texts().filter((text) => /studio|box|mini/.test(text))).toHaveLength(7);
    await change((v) => (v.settings.machines_on = false));
    expect(rows().some((label) => /Far away|Out of reach/.test(label))).toBe(false);
  });

  test("a session is in the first group that fits, and idle while its machine is off", () => {
    const FITS = [["waiting", true, "waiting"], ["error", true, "errors"], ["question", false, "needs"], ["quiet", true, "needs"], ["unseen", false, "needs"], ["working", false, "working"], ["quiet", false, "idle"], ["exited", false, "idle"]];
    for (const [mark, unseen, group] of FITS) expect([mark, unseen, groupOf({ mark, unseen }), groupOf({ mark, unseen }, false)]).toEqual([mark, unseen, group, "idle"]);
  });

  test("goes to the next, marks one or all as read, and says when nobody waits", async () => {
    await press("fleet-read-ses_5");
    await press("fleet-read-all");
    expect([sent, open()]).toEqual([[{ type: "session.mark_unread", session: "ses_5", unread: false }, { type: "session.mark_all_read" }], ["Fleet"]]);
    forget();
    await press("fleet-next");
    expect([sent, open()]).toEqual([[{ type: "session.next_needing_you" }], []]);
    await opened("fleet", (v) => ((v.attention.rows = []), (v.sessions = {})));
    expect([pressable(button("fleet-next")), last(top(), "submit_disabled"), nothings(), texts().includes("Nothing needs you.")]).toEqual([false, true, ["No open sessions"], true]);
  });
});

// ---- the usage ----

describe("the usage", () => {
  beforeEach(() => opened("usage"));
  const facts = () => named("KeyValueRow").map((one) => one.args);

  test("has the totals, and each account with its limits, its credits and its models", async () => {
    expect(texts()).toEqual(expect.arrayContaining(["$1.00", "1.2k tokens · 3 turns", "$10.00", "$40.00", "4.0M tokens · 3 turns", "Claude Code · .claude-work", "Read 5m ago", "5h window", "Resets in 2h", "opus · Weekly"]));
    expect(named("Badge").map((one) => [one.args[0], last(one, "tone")])).toEqual([["Max", undefined], ["96% used", "danger"], ["Unknown", "neutral"]]);
    expect(named("StatusPill").map((one) => one.args)).toEqual([["danger", "Limit reached"]]);
    // what an account doesn't say is not nothing
    expect(facts()).toEqual([["Used", "1.2k tokens · $1.00"], ["Credits", "$4 left"], ["opus", "1.0k tokens · $0.90"], ["Status", "Signed out"], ["Used", "Not reported"]]);
    await pick("usage-models", 2);
    expect(facts().slice(2, 4)).toEqual([["opus", "3.0M tokens · $35.00"], ["haiku", "1.0k tokens · $1.00"]]);
  });

  test("is read again when asked, once at a time", async () => {
    const reading = () => last(button("usage-refresh"), "loading");
    await press("usage-refresh");
    expect([sent, open(), reading()]).toEqual([[{ type: "usage.refresh" }], ["Usage"], false]);
    await change((v) => (v.usage.rows[0].refreshing = true));
    expect(reading()).toBe(true);
    await change((v) => (v.usage = { rows: [], roles: [] }));
    expect(nothings()).toEqual(["No usage reported yet"]);
  });

  test("what failed, what is old and a limit whose time is over are each said, and no number stands for them", async () => {
    await change((v) => {
      v.usage.rows[0].problem = "It did not answer";
      v.usage.rows[0].limits = [{ name: "", percent: 96, minutes: 300, resets: NOW + 7_000_000 }, { name: "", percent: 50, minutes: 10080, resets: NOW - 1000 }];
      v.usage.rows[1].state = { kind: "no_limits", paid_by: "api_key" };
    });
    expect([texts().includes("It did not answer"), named("StatusPill").map((one) => one.args[1])]).toEqual([true, ["Limit reached", "Refresh failed"]]);
    expect(named("Badge").map((one) => [one.args[0], last(one, "tone")]).slice(1)).toEqual([["96% used", "neutral"], ["No new data", "neutral"]]);
    expect(facts()).toContainEqual(["Status", "No plan limits (API key)"]);
  });

  test("what the subagents used stands beside the others, when there were any", async () => {
    const runs = (n: number) => ({ runs: n, tokens: 1000, usd: 1 });
    const role = (name: string | undefined, n: number, more = {}) => ({ role: name, today: runs(n), week: runs(n), month: runs(n), ...more });
    await change((v) => (v.usage.roles = [role(undefined, 2), role("reviewer", 1, { average_ms: 1400 }), role("scout", 0)]));
    expect(facts().slice(-2)).toEqual([["Parent", "2 runs · 1.0k tokens · $1.00"], ["reviewer", "1 run · 1.0k tokens · $1.00 · 1s on average"]]);
    await change((v) => (v.usage.roles = [role(undefined, 2)]));
    expect(facts().some(([name]) => name === "Parent")).toBe(false);
  });

  test("a limit's length and the time to its reset are in one unit", () => {
    expect([10080, 4320, 300, 45, 0].map((minutes) => spanOf({ name: "", minutes }))).toEqual(["Weekly", "3d window", "5h window", "45m window", "Limit"]);
    expect([-5, 60, 7000, 86400 * 4].map((s) => until(1000 + s * 1000, 1000))).toEqual(["0m", "1m", "2h", "4d"]);
  });
});

// ---- the notifications ----

describe("the notifications", () => {
  beforeEach(() => opened("notifications"));
  const titles = () => rows().map((label) => label.split(" · ")[0]);

  test("are listed, all or the unread, and lead to where they are from", async () => {
    expect(titles()).toEqual(["Fix login", "Nightly", "Account"]); // the last one leads nowhere and is read
    expect(texts()).toContain("Long gone");
    await pick("notices-filter", 1);
    expect([titles(), texts().includes("Long gone")]).toEqual([["Fix login", "Nightly"], false]);
    const read = (notice: string) => ({ type: "notice.mark_read", which: { notice } });
    await click("Fix login · Needs you · unread");
    // its tab is not the one in front of its session
    expect([sent, open()]).toEqual([[read("ntc_1"), { type: "tab.focus", tab: "tab_21" }], []]);
    await opened("notifications", (v) => delete v.tabs.tab_21);
    await click("Fix login · Needs you · unread");
    expect(sent).toEqual([read("ntc_1"), { type: "session.focus", session: "ses_2" }]);
    await opened("notifications");
    await click("Nightly · Job finished · unread");
    expect([sent, open()]).toEqual([[read("ntc_2"), { type: "view.left_tab", tab: "all_jobs", keep_layout: true }], []]);
    await opened("notifications");
    await click("Account · Error");
    expect([store.getState().ui, sent, PAGES.some(([id]: any) => id === "harnesses")]).toEqual([{ settings_open: true, settings_page: "harnesses" }, [], true]);
    await opened("notifications", (v) => (v.notifications.rows[3].conversation = "conv_3")); // its session is closed, and opens
    await click("Long gone · Finished");
    expect(sent).toEqual([{ type: "session.open", conversation: "conv_3" }]);
  });

  test("are marked as read, one or all, and cleared; it stays open", async () => {
    for (const id of ["notice-read-ntc_2", "notices-read-all", "notices-clear"]) await press(id);
    expect([sent, open()]).toEqual([[{ type: "notice.mark_read", which: { notice: "ntc_2" } }, { type: "notice.mark_read", which: { all: true } }, { type: "notice.clear" }], ["Notifications"]]);
    await change((v) => ((v.notifications.unread = 0), v.notifications.rows.forEach((one: any) => (one.read = true))));
    expect([pressable(button("notices-read-all")), titles()]).toEqual([false, ["Fix login", "Nightly", "Account"]]);
    await pick("notices-filter", 1);
    expect(nothings()).toEqual(["Nothing unread"]);
    await change((v) => (v.notifications.rows = []));
    expect([nothings(), pressable(button("notices-clear"))]).toEqual([["No notifications"], false]);
  });

  const mail = (id: string, more: any = {}) => ({ mail: id, from: { agent: "agt_10", harness: "pi", title: "Session 1" }, bytes: 1536, state: "awaiting_approval", expects_reply: false, ...more });
  const held = (text: string, from: any = { kind: "agent", agent: "agt_90", role: "atlas" }) => ({ text, at: NOW, from, maybe_there: false });
  const holds = (v: any, tab: string, held_why: string | undefined, ...texts: any[]) => Object.assign(v.tabs[tab].shows, { held: texts, held_why, held_revision: 7 });

  test("above them is all that waits for an agent, of every session, and only while something does", async () => {
    expect(cards().filter((name) => name.startsWith("Waiting"))).toEqual([]);
    await change((v) => {
      v.tabs.tab_10.shows.waiting_mail = [mail("mail_1", { state: "queued" }), mail("mail_9", { state: "delivered" })];
      v.tabs.tab_21.shows.waiting_mail = [mail("mail_2", { expects_reply: true })];
      v.tabs.tab_40.shows.waiting_mail = [mail("mail_3")];
      v.agents.agt_40.muted = true;
      holds(v, "tab_50", "user_typing", held("Say: Claude is working\nnow"), held("More"));
      holds(v, "tab_30", "working", held("Hello", { kind: "user_here" }));
    });
    expect(cards()).toContain("Waiting messages · 5");
    // what the user has to approve is first
    expect(titles().slice(0, 5)).toEqual(["Show the tab: Session 1 asks Fix login", "Show the tab: Session 1 writes to What is Odin", "Show the tab: Session 1 writes to Session 1", "Show the tab: Broken", "Show the tab: Rename me"]);
    for (const id of ["wait-approve-mail_2", "wait-drop-mail_2", "wait-unmute-mail_3", "wait-drop-mail_1", "wait-send-tab_50", "wait-drop-held-tab_50"]) await press(id);
    expect([sent, open()]).toEqual([
      [
        { type: "agent.mail_approve", mail: "mail_2" }, { type: "agent.mail_drop", mail: "mail_2" }, { type: "agent.mute", agent: "agt_40", muted: false }, { type: "agent.mail_drop", mail: "mail_1" },
        { type: "agent.held", agent: "agt_50", action: "send_first", revision: 7 }, { type: "agent.held", agent: "agt_50", action: "drop_all", revision: 7 },
      ],
      ["Notifications"],
    ]);
    // the core refuses these: a muted tab's, one that waits for no word, and one whose agent is at work
    expect([button("wait-approve-mail_3"), button("wait-approve-mail_1"), pressable(button("wait-send-tab_30"))]).toEqual([undefined, undefined, false]);
    expect(texts()).toEqual(expect.arrayContaining(["pi · 1.5 KB · its tab is muted: unmute it to approve", "2 from Atlas · you are typing a message · “Say: Claude is working”", "1 from you · it is working · “Hello”"]));
    // approvals are counted with the unread; what is queued or held is not
    expect(named("HeaderBar").length && named("Badge").map((one) => one.args[0])).toEqual(["4"]);
    forget();
    await click("Show the tab: Session 1 asks Fix login");
    expect([sent, open()]).toEqual([[{ type: "tab.focus", tab: "tab_21" }], []]);
  });

  test("a held message goes now only where the core lets it, and says what that does", async () => {
    for (const [why, can] of [[undefined, true], ["user_typing", true], ["maybe_there", true], ["not_running", false], ["starting", false], ["sending", false], ["working", false], ["waiting_for_user", false], ["no_paste", false], ["unknown", false], ["parked", false]] as const) {
      await change((v) => holds(v, "tab_50", why, held("Hello")));
      expect([why, pressable(button("wait-send-tab_50"))]).toEqual([why, can]);
    }
    await change((v) => holds(v, "tab_50", "maybe_there", held("Hello")));
    expect(last(button("wait-send-tab_50"), "tooltip")).toContain("once more");
  });

  test("early Escape on an optimistic open cancels core focus and ignores the late echo", async () => {
    await show();
    core.on("view.focus", () => LATER);
    setUi({ notifications_open: true, notifications_pending: true });
    expect(open()).toEqual(["Notifications"]);
    // Escape before the core tells of the focus
    await escape();
    expect([open(), sent]).toEqual([[], [{ type: "view.focus", widget: "" }]]);
    // what the click before it asked for arrives
    await focus("notifications");
    expect(open()).toEqual([]);
    // the cancel finishes and the core clears the focus
    await focus("");
    core.finish(core.running("view.focus"), {});
    await settled();
    expect(open()).toEqual([]);
    await focus("notifications"); // the next one is meant
    expect(open()).toEqual(["Notifications"]);
  });
});

// ---- a message to an agent ----

describe("a message", () => {
  const ask = async (to: any = {}, edit = (_: any) => {}) => {
    await show(edit);
    setUi(messageTo(to));
    await settled();
  };
  const again = async (to: any) => (setUi(messageTo(to)), await settled());
  const field = () => named("TextArea")[0]?.args[0];
  const type = (text: string) => field().set_value(text);
  const send = async (text: string) => (type(text), await press("message-send"));
  const offered = () => rows().map((label) => label.replace(/^Message ([^,]+), .*$/, "$1"));
  const note = () => named("Text").filter((one) => last(one, "wrap") !== undefined || one.calls.some(({ name }) => name === "wrap")).map((one) => one.args[0]).at(-1);

  test("goes to the tab by its kind, as it was typed, and closes", async () => {
    for (const to of ["tab_10", "tab_20", "tab_21", "tab_30", at("tab_60")]) {
      await ask({ tab: to });
      expect([open().length, field().focused]).toEqual([1, 1]);
      await send("  Look at it\nand run the tests ");
      expect([sent, open(), flags()]).toEqual([[{ type: "agent.send", to, text: "Look at it\nand run the tests", wake: true }], [], []]);
    }
    expect(toasts).toEqual(["Sent to Far away"]);
    for (const [reply, said] of [[{ state: "queued" }, "Fix login gets it once it is idle"], [{ state: "queued", waits: "it is working" }, "Fix login gets it later: it is working"]] as const) {
      await ask({ tab: "tab_20" });
      core.on("agent.send", () => ({ mail: "mail_1", ...reply }));
      type("Hello");
      await submit(); // ⌘↩
      expect(toasts).toEqual([said]);
    }
  });

  test("only an agent that the core takes one for is offered", async () => {
    await ask({}, (v) => {
      v.agents.agt_40.harness = "antigravity"; // takes none
      v.agents.agt_50.activity = { state: "exited", outcome: { result: "done", warnings: [] } };
    });
    expect(offered()).toEqual(["Fix login", "Fix login", "Broken", "Far away", "Atlas", "Session 1"]); // (the one in front of the user last; Out of reach's machine is off)
    await ask({ session: "ses_5" }, (v) => (v.agents.agt_50.activity = { state: "not_started" }));
    expect([field(), nothings()]).toEqual([undefined, ["No agent to write to"]]);
    await ask(null, () => {});
    expect(offered().length).toBeGreaterThan(5);
  });

  test("it says that a message is held only when it is", async () => {
    const said = async (more: any) => (await show((v) => Object.assign(v.tabs.tab_30.shows, more)), takersOf({ ...store.getState().views }).find((one: any) => one.tab === "tab_30").note);
    const one = { text: "Hello", at: NOW, from: { kind: "user_here" }, maybe_there: false };
    expect(await said({})).toBe("");
    expect(await said({ held: [one] })).toBe("Held until it is idle. · 1 message waits already.");
    expect(await said({ held_why: "waiting_for_user" })).toContain("held");
    expect(await said({ held_why: "working", held: [one, one] })).toBe("Held until its turn is over. · 2 messages wait already.");
    await ask({ tab: "tab_30" }, (v) => (v.tabs.tab_30.shows.held_why = "working"));
    expect([note(), pressable(button("message-send"))]).toEqual(["Held until its turn is over.", false]);
    type("Hello"); // held, so taken
    expect(pressable(button("message-send"))).toBe(true);
  });

  test("of several agents one is chosen first: by a click, or with Enter after a search", async () => {
    await ask({ session: "ses_2" });
    expect([field(), rows().length, sent]).toEqual([undefined, 2, []]);
    await click("Message Fix login, website · Reviewer · Codex");
    await send("Hello");
    expect(sent).toEqual([{ type: "agent.send", to: "tab_21", text: "Hello", wake: true }]);
    await ask({ session: "ses_1" }); // it has one
    expect(field()).toBeDefined();
    await ask();
    named("Input")[0].args[0].set_value("far");
    await submit();
    await send("Hello");
    expect(sent).toEqual([{ type: "agent.send", to: at("tab_60"), text: "Hello", wake: true }]);
    await show((v) => (v.tabs = {}));
    await again({});
    expect(nothings()).toEqual(["No agent to write to"]);
    await press("message-new");
    expect([ran, open()]).toEqual([["new_session"], []]);
    await show(null);
    await again({});
    expect(nothings()).toEqual(["Not read yet"]);
  });

  test("what was typed is kept for its agent until it is sent", async () => {
    await ask({ tab: "tab_10" });
    type("For ten");
    await escape();
    await again({ tab: "tab_20" });
    expect(field().value()).toBe("");
    type("For twenty");
    await press("message-other");
    await click("Message Session 1, deckhand · pi");
    expect(field().value()).toBe("For ten");
    await press("message-send");
    await again({ tab: "tab_10" });
    expect(field().value()).toBe("");
    await escape();
    await again({ tab: "tab_20" });
    expect(field().value()).toBe("For twenty");
  });

  test("a refusal is said in the dialog, and the text stays", async () => {
    await ask({ tab: "tab_10" });
    for (const [refusal, words] of [
      [refuse("busy", "pi waits for your answer first."), "Not sent. pi waits for your answer first."],
      [Object.assign(refuse("queue_full"), { refusal: { code: "queue_full", message: "Full.", detail: { kind: "room", used: 8, would_be: 9, limit: 8 } } }), "Not sent. 8 messages wait for it already, and no more can."],
    ] as const) {
      core.on("agent.send", () => refusal as any);
      await send("Hello");
      expect([open().length, field().value(), texts().includes(words), toasts]).toEqual([1, "Hello", true, []]);
    }
    type("Hello!");
    expect(texts().some((text) => String(text).startsWith("Not sent"))).toBe(false);
  });

  test("it is not sent while the core would refuse it, and the dialog says why", async () => {
    await ask({ tab: "tab_10" });
    type("Hello");
    const stopped = () => [last(button("message-send"), "disabled"), last(top(), "submit_disabled"), texts().some((text) => /not connected|machine is offline|no longer running/.test(text))];
    expect(stopped()).toEqual([false, false, false]);
    setUi(OFF);
    await settled();
    expect(stopped()).toEqual([true, true, true]);
    setUi(ON);
    await change((v) => (v.agents.agt_10.activity = { state: "exited", outcome: { result: "done", warnings: [] } })); // it is gone while one writes
    expect([stopped(), field().value()]).toEqual([[true, true, true], "Hello"]);
    await ask({ tab: at("tab_60") });
    type("Hello");
    await change((v) => (v.workspaces.machines[0].state = "offline"));
    expect([stopped(), texts().includes("Its machine is offline. Your text is kept.")]).toEqual([[true, true, true], true]);
    await change((v) => (v.workspaces.machines[0].state = "online"));
    expect(stopped()).toEqual([false, false, false]);
    type("  ");
    expect(stopped()).toEqual([true, true, false]);
    expect(sent).toEqual([]);
  });

  test("an answer that comes late touches no other agent's dialog", async () => {
    for (const answer of [{ mail: "mail_1", state: "delivered" } as const, refuse("busy", "It is at work.")]) {
      await ask({ tab: "tab_10" });
      core.on("agent.send", () => LATER);
      type("For ten");
      await press("message-send");
      expect([last(button("message-send"), "loading"), pressable(button("message-send"))]).toEqual([true, false]); // and not twice
      await escape();
      await again({ tab: "tab_20" });
      type("For twenty");
      core.finish(core.running("agent.send"), answer);
      await settled();
      const ok = "state" in answer;
      expect([open(), field().value(), texts().some((text) => String(text).startsWith("Not sent"))]).toEqual([["Message Fix login"], "For twenty", false]);
      expect(toasts).toEqual([ok ? "Sent to Session 1" : "Session 1 did not get your message, which is kept. It is at work."]);
      await escape();
      await again({ tab: "tab_10" });
      expect(field().value()).toBe(ok ? "" : "For ten");
    }
  });

  test("it goes once, and what was typed since stays there", async () => {
    await ask({ tab: "tab_10" });
    core.on("agent.send", () => LATER);
    type("Hello");
    const enter = last(top(), "on_submit");
    enter(cx);
    enter(cx); // before it is drawn again
    await settled();
    expect(sent.length).toBe(1);
    type("Hello, and more");
    core.finish(core.running("agent.send"), { mail: "mail_1", state: "delivered" });
    await settled();
    expect([open(), field().value(), toasts]).toEqual([["Message Session 1"], "Hello, and more", ["Sent to Session 1"]]);
  });

  test("the sidebar and the work, still on the old core, are told why a tab there takes none", () => {
    const tab = (id: number, session: number, more: object = {}) => ({ id, session, kind: "claude", harness: "claude", status: "running", ...more });
    const items = [
      tab(10, 1), tab(11, 1, { harness: "agy" }), tab(12, 2, { status: "exited" }), tab(13, 3, { harness: "codex", peer_supported: false }), tab(14, 4, { harness: "codex", peer_supported: false }),
      tab(15, 5, { machine: 8 }), tab(16, 6, { kind: "shell" }),
    ];
    const old = { tabs: { items }, sessions: { open: [1, 2, 3, 4, 5, 6].map((id) => ({ id, project: id === 4 ? 4 : 1 })) }, workspaces: { items: [{ id: 1 }, { id: 4, group: "chats" }], machines: [{ no: 8, status: "offline" }] } };
    expect(items.map((one) => refusalOf(old, one))).toEqual(["", "Antigravity takes none", "Its agent is not running", "Its Codex is too old", "", "Its machine is offline", null]);
    expect([1, 2, 3, 4, 5, 6].map((id) => sessionRefusal(old, id))).toEqual(["", "Its agent is not running", "Its Codex is too old", "", "Its machine is offline", null]);
  });

  test("when nobody knows whether it was sent, that is said, and it is not sent again by itself", async () => {
    await ask({ tab: "tab_10" });
    core.on("agent.send", () => LATER);
    type("Hello");
    await press("message-send");
    core.restart();
    for (let i = 0; i < 100 && last(button("message-send"), "loading"); i++) await settled();
    expect([sent.length, open().length, field().value(), texts().includes("It may have been done or not: look before you do it again."), texts().some((text) => String(text).startsWith("Not sent"))]).toEqual([1, 1, "Hello", true, false]);
  });

  test("says that an agent works only when it is that one, and where several are, nothing", async () => {
    const pills = () => named("StatusPill").map((one) => one.args[1]);
    await ask({ tab: "tab_30" }, (v) => (v.tabs.tab_30.mark = "working"));
    expect(pills()).toEqual(["Running"]);
    await ask({ tab: "tab_21" }, (v) => ((v.sessions.ses_2.mark = "working"), (v.tabs.tab_20.mark = "working"))); // the other one does
    expect(pills()).toEqual(["Idle"]);
    await change((v) => (v.tabs.tab_21.mark = "waiting"));
    expect(pills()).toEqual(["Waiting"]);
  });

  test("its tab is shown from it, with the text kept; closed, it watches nothing", async () => {
    await ask({ tab: "tab_21" });
    type("Half a");
    await press("message-tab");
    expect([sent, open()]).toEqual([[{ type: "tab.focus", tab: "tab_21" }], []]);
    const before = redraws;
    await change((v) => (v.tabs.tab_21.mark = "waiting"));
    expect(redraws).toBe(before);
    await again({ tab: "tab_21" });
    expect(field().value()).toBe("Half a");
  });

  test("a draft stays bound to the conversation it started for", async () => {
    await ask({ tab: "tab_10" }, (v) => (v.agents.agt_10.conversation = "conv_1"));
    type("For conv one");
    await change((v) => (v.agents.agt_10.conversation = "conv_2"));
    await press("message-send");
    expect(sent).toEqual([{ type: "agent.send", to: "tab_10", text: "For conv one", wake: true, conversation: "conv_1" }]);
  });
});

describe("review invariants", () => {
  test("a held refusal shows the tab that holds it, and hidden urgent sessions stay in project details", async () => {
    await opened("chats", (v) => {
      v.sessions.ses_99 = session(99, "Urgent hidden", { project: "prj_1", hidden: true, mark: "waiting" });
    });
    // held refusal focuses the holding tab
    core.on("session.open", () => Object.assign(refuse("still_running"), { refusal: { code: "still_running", message: "Open in another tab", detail: { kind: "held", agent: "agt_10", tab: "tab_10" } } }) as any);
    await press("chats-go-conv_3");
    expect(sent).toEqual([{ type: "session.open", conversation: "conv_3" }, { type: "tab.focus", tab: "tab_10" }]);
    // hidden waiting session stays visible in Projects
    await opened("projects", (v) => {
      v.sessions.ses_99 = session(99, "Urgent hidden", { project: "prj_1", hidden: true, mark: "waiting" });
    });
    expect(rows().some((label) => label.includes("Urgent hidden"))).toBe(true);
  });

  test("Chats Enter respects session.open permission, and an open prompt checks permissions and ignores late refusals on newer text", async () => {
    await opened("chats", (v) => {
      v.actions = { can: ["session.focus", "conversation.rename", "session.hide", "agent.start"] };
    });
    named("SearchInput")[0].args[0].set_value("question");
    draw();
    expect(last(top(), "submit_disabled")).toBe(true);
    last(top(), "on_submit")(cx);
    await settled();
    expect(sent).toEqual([]);
    // open rename prompt cannot submit while offline, and a late refusal does not attach to newer text
    await opened("chats");
    await press("chats-rename-ses_5");
    setUi(OFF);
    await settled();
    await submit();
    expect([sent, texts().some((t) => String(t).includes("Not connected"))]).toEqual([[], true]);
    setUi(ON);
    await settled();
    core.on("conversation.rename", () => LATER);
    named("Input")[0].args[0].set_value("First try");
    await submit();
    named("Input")[0].args[0].set_value("Second try");
    core.finish(core.running("conversation.rename"), refuse("busy", "Old error"));
    await settled();
    expect(texts()).not.toContain("Old error");
    expect(toasts.some((msg) => String(msg).includes("Old error"))).toBe(true);
  });
});
