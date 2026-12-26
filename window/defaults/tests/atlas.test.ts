// Atlas's pages, and which page is over which. (What draws them: jobs.ts.)
import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { lint } from "../../../scripts/check-ui-kit.mjs";
import { add, answers, Atlas, atlas, begin, cancel, choose, command, control, CORE, cx, desk, draw, end, everything, focused, go, isClosed, job, jobs, Jobs, modal, named, notes, NOW, open, page, panel, press, read, rig, row, rows, sameIdTwice, sameStateTwice, sent, services, Services, settle, setUi, slice, state, store, TABS, take, texts, toasts, VIEWS } from "./jobs";
import { last } from "./load";
beforeEach(begin);
afterEach(end);

// ---- Atlas ----

describe("Atlas opens and closes", () => {
  test("for each that asks for one of its pages, on that page", async () => {
    const asks: [any, any, any, string][] = [
      [{ atlas_open: true }, {}, {}, "inbox"],
      [{ atlas_open: true, atlas_tab: "log" }, {}, {}, "log"],
      [{ atlas_open: true, atlas_tab: "no such tab" }, {}, {}, "inbox"],
      [{}, { focus_widget: "atlas" }, {}, "inbox"],
      [{}, { focus_widget: "atlas", focus_target: "inbox" }, {}, "inbox"],
      [{}, { focus_widget: "atlas", focus_target: "memory" }, {}, "memory"],
      [{}, { focus_widget: "atlas", focus_target: "log" }, {}, "log"],
    ];
    for (const [ui, navigation, atlas, shown] of asks) {
      await open(Atlas, ui, { navigation, atlas: { ...VIEWS().atlas, ...atlas } });
      expect([ui, navigation, page()]).toEqual([ui, navigation, shown]);
      await press("atlas-back");
      // the core does as it was told
      slice("navigation", { focus_widget: "", focus_target: undefined, left_tab: "sessions" });
      slice("atlas", { open: false });
      await settle();
      expect(page()).toBe("");
    }
  });

  test("Services, Fleet and Usage are not its pages: it does not open for them", async () => {
    expect(TABS.map(([, name]: string[]) => name)).toEqual(["Inbox", "Memory", "Activity & Audit"]);
    for (const navigation of [{ focus_widget: "fleet" }, { focus_widget: "usage" }, { focus_widget: "services" }, { left_tab: "services" }]) {
      await open(Atlas, {}, { navigation });
      expect([navigation, isClosed(), everything]).toEqual([navigation, true, []]);
    }
    // nor does it go for a window over it, where it is open
    for (const focus_widget of ["fleet", "usage"]) {
      await open(Atlas, { atlas_open: true, atlas_tab: "log" }, { navigation: {} });
      everything.length = 0;
      slice("navigation", { focus_widget });
      await settle();
      expect([focus_widget, page(), everything]).toEqual([focus_widget, "log", []]);
    }
  });

  test("closing takes back only what is there to take back", async () => {
    await open(Atlas, { atlas_open: true }, { navigation: { focus_widget: "palette" } });
    await press("atlas-back");
    expect(everything).toEqual([]);
    await open(Atlas, {}, { navigation: { focus_widget: "atlas", focus_target: "inbox" }, atlas: { ...VIEWS().atlas, open: true } });
    await press("atlas-back");
    expect(everything).toEqual([{ type: "set_focus", widget: "" }, { type: "set_home", open: false }]);
  });

  test("the last that asked chooses the page, and the core's focus follows it", async () => {
    const told = async (focus_target: string) => (slice("navigation", { focus_widget: "atlas", focus_target }), settle());
    await open(Atlas, {}, { navigation: { focus_widget: "atlas", focus_target: "inbox" } });
    await go("memory");
    expect([page(), sent.splice(0)]).toEqual(["memory", [{ type: "set_focus", widget: "atlas:memory" }]]);
    await go("log");
    await told("memory"); // its own, told late
    expect(page()).toBe("log");
    await told("log");
    expect([page(), sent.splice(0)]).toEqual(["log", [{ type: "set_focus", widget: "atlas:log" }]]);
    await told("inbox"); // the user's, from the menu
    expect(page()).toBe("inbox");
    setUi({ atlas_tab: "memory" });
    await settle();
    expect(page()).toBe("memory");
  });

  test("the keyboard that is another's is not taken", async () => {
    await open(Atlas, { atlas_open: true }, { navigation: { focus_widget: "palette" } });
    expect(everything).toEqual([]);
  });

  test("Home is its chat, whatever page was there before; a page shows when it is asked for", async () => {
    await open(Atlas, {}, { atlas: { ...VIEWS().atlas, open: true } });
    expect([page(), everything]).toEqual(["", []]); // ⌘J: nothing takes the keyboard from its terminal
    setUi({ atlas_open: true });
    await settle();
    expect(page()).toBe("inbox");
    await go("chat");
    expect(everything.at(-1)).toEqual({ type: "set_home", open: true });
    slice("navigation", { focus_widget: "" });
    await settle();
    expect([page(), store.getState().atlas.open]).toEqual(["", true]);
    for (const [atlas_open, shown] of [[true, "inbox"], [false, ""]]) {
      setUi({ atlas_open });
      await settle();
      expect(page()).toBe(shown);
    }
    slice("atlas", { open: false });
    setUi({ atlas_open: true, atlas_tab: "memory" });
    await settle();
    expect(page()).toBe("memory");
    slice("atlas", { open: true }); // ⌘J, over a page that is there without Home
    slice("navigation", { focus_widget: "" });
    await settle();
    expect([page(), store.getState().ui.atlas_open]).toEqual(["", false]);
  });

  test("the tab the core keeps for a page is that page, and its chat is there without it", async () => {
    // home_ensure_pinned_tabs, src/core/home.odin: the names are the core's
    const CORE_HOME = read(`${CORE}home.odin`);
    for (const [, name] of TABS) expect(CORE_HOME).toContain(`return "${name}"`);
    const front = async (active_tab: number) => {
      slice("sessions", { open: [{ id: 4, title: "Fix the sidebar" }, { id: 9, home: true, active_tab }] });
      await settle();
    };
    const tabs = { items: [{ id: 91, session: 9, kind: "pi", title: "Atlas" }, ...TABS.map(([, title]: string[], i: number) => ({ id: 92 + i, session: 9, kind: "atlas_view", title })), { id: 99, session: 9, kind: "shell", title: "zsh" }] };
    await open(Atlas, {}, { tabs, atlas: { ...VIEWS().atlas, open: true }, sessions: { ...VIEWS().sessions, current: 9 } });
    await front(91);
    for (const [i, [id]] of TABS.entries()) {
      await front(92 + i); // ⌘2, or the next tab
      expect(page()).toBe(id);
    }
    everything.length = 0;
    await front(99);
    expect([page(), everything.filter((one) => one.type === "focus_tab")]).toEqual(["", []]);
    // a page over that shell, and Chat is the chat, not the shell under the page
    setUi({ atlas_open: true, atlas_tab: "log" });
    await settle();
    expect(page()).toBe("log");
    await go("chat");
    expect([page(), everything.filter((one) => one.type === "focus_tab")]).toEqual(["", [{ type: "focus_tab", tab_id: 91 }]]);
    // back to the chat from such a tab: the core would show nothing of its own
    await front(93);
    everything.length = 0;
    await go("chat");
    expect(everything).toContainEqual({ type: "focus_tab", tab_id: 91 });
    await front(91);
    expect(page()).toBe("");
    // a notification's way to a tab that is not a page, also the one that was left in front, and with a page over the
    // work: that tab. (⌘J and the Atlas button ask for the chat's own: `Does::AtlasChat`.)
    for (const [left, atlas_open] of [[99, false], [99, true], [91, true]] as const) {
      await front(left);
      slice("atlas", { open: false });
      setUi({ atlas_open });
      await settle();
      everything.length = 0;
      slice("atlas", { open: true });
      await front(99);
      expect([left, page(), everything.filter((one) => one.type === "focus_tab")]).toEqual([left, "", []]);
    }
    // away with a page in front, and ⌘J: the chat; to a page's tab from elsewhere: that page
    await front(92);
    slice("atlas", { open: false });
    await settle();
    everything.length = 0;
    slice("atlas", { open: true });
    await settle();
    expect([page(), everything.at(-1)]).toEqual(["", { type: "focus_tab", tab_id: 91 }]);
    await front(91);
    slice("atlas", { open: false });
    await settle();
    slice("atlas", { open: true });
    await front(93);
    expect(page()).toBe("memory");
  });

  test("the core's way to the chat never shows the page, before Home is there or after", async () => {
    await open(Atlas, {}, { navigation: { focus_widget: "atlas", focus_target: "chat" } });
    expect([page(), everything]).toEqual(["", [{ type: "set_focus", widget: "" }, { type: "set_home", open: true }]]);
    slice("atlas", { open: true });
    await settle();
    slice("navigation", { focus_widget: "", focus_target: undefined });
    await settle();
    expect(page()).toBe("");
  });

  test("⌘J is the chat each time, and goes back; its bar and the core have ways from a page to it", async () => {
    const ways: [string, (core: any) => any][] = [["its bar", () => go("chat")], ["the core's way", (core) => core({ type: "set_focus", widget: "atlas:chat" })]];
    for (const [way, chat] of ways) {
      const core = desk();
      const there = () => [page(), store.getState().atlas.open, store.getState().navigation.focus_widget];
      await open(Atlas);
      for (let i = 0; i < 2; i++) {
        await core({ type: "set_home", open: true });
        expect([way, there()]).toEqual([way, ["", true, ""]]);
        setUi({ atlas_open: true });
        await settle();
        expect([way, there()]).toEqual([way, ["inbox", true, "atlas"]]);
        await chat(core);
        expect([way, there()]).toEqual([way, ["", true, ""]]);
        await core({ type: "set_home", open: false });
        expect([way, there()]).toEqual([way, ["", false, ""]]);
      }
    }
  });

  test("a page opened from its bar goes with Home, also when no session comes after it", async () => {
    for (const current of [0, 9]) {
      await open(Atlas, {}, { atlas: { ...VIEWS().atlas, open: true }, sessions: { current: 9, open: [{ id: 9, home: true }] } });
      setUi({ atlas_open: true, atlas_tab: "memory" });
      await settle();
      expect([page(), store.getState().ui.atlas_open]).toEqual(["memory", true]);
      slice("atlas", { open: false });
      slice("sessions", { current });
      slice("navigation", { focus_widget: "", focus_target: undefined });
      await settle();
      expect([current, page(), store.getState().ui.atlas_open]).toEqual([current, "", false]);
      slice("atlas", { open: true });
      await settle();
      expect(page()).toBe("");
    }
  });

  test("a chat that does not start is said, and the page is not lost", async () => {
    rig.answers = { set_home: new Error("no pi") };
    await open(Atlas, { atlas_open: true, atlas_tab: "memory" });
    await go("chat");
    expect([page(), toasts]).toEqual(["memory", ["no pi"]]);
  });

  test("no state and no id is in two places on any page, through every switch", async () => {
    await atlas("inbox");
    for (const id of ["inbox", "memory", "log", "memory", "inbox", "log", "inbox", "log"]) {
      await go(id);
      expect([id, page(), sameStateTwice(), sameIdTwice()]).toEqual([id, id, [], []]);
    }
    expect(texts()).toContain("Two copies of the notes");
    await services();
    expect([sameStateTwice(), sameIdTwice()]).toEqual([[], []]);
  });

  test("whatever is pressed on any page is a command the core has", async () => {
    rig.answers = { memory_timeline: { scopes: [{ scope: "atlas", project_id: 0, pending_count: 1, label: "Atlas" }, { scope: "/gone", project_id: 0, pending_count: 2, label: "gone" }], total_pending: 3 }, memory_search: { total: 0, hits: [] } };
    for (const show of [...TABS.map(([id]: string[]) => () => atlas(id)), () => services()]) {
      await show();
      const ids = draw().filter((one) => ["Button", "IconButton"].includes(one.component)).map((one) => one.args[0]);
      expect(ids.length).toBeGreaterThan(2);
      for (const button of ids) {
        await show();
        if (last(control(button), "disabled") !== true) await press(button);
        for (const one of named("ConfirmModal")) if (one.args[0].shown) await modal("ConfirmModal", "on_confirm");
      }
    }
    expect(new Set(everything.map((one) => one.type)).size).toBeGreaterThan(15);
  });
});

describe("Jobs, Services and Atlas over the same window", () => {
  /** All of them, as they are in the window: Atlas above Services above Jobs. */
  async function pages(ui: any = {}) {
    const core = desk();
    await open(Jobs, ui);
    const jobs = panel;
    await add(Services);
    const under = panel;
    await add(Atlas);
    const atlas = panel;
    /** What is on screen, the one on top last. */
    const seen = () => {
      const shown = [[jobs, "jobs"], [under, "services"]].filter(([one]) => ((rig.panel = one), !isClosed())).map(([, name]) => name);
      rig.panel = atlas;
      return [...shown, ...(isClosed() ? [] : [page()])].join(" under ");
    };
    /** The form that the core's way to a new job opened. */
    const leave = async () => {
      rig.panel = jobs;
      if (jobs.form.overlay.shown) await cancel(jobs.form.overlay);
      rig.panel = atlas;
    };
    return { core, seen, leave };
  }
  const JOBS = { type: "set_left_tab", tab: "all_jobs", keep_layout: true };
  const SERVICES = { type: "set_left_tab", tab: "services", keep_layout: true };

  test("from every page of Atlas, the core's way to Jobs or Services shows that, and closing it shows none", async () => {
    for (const [id] of TABS) {
      for (const [way, there] of [[JOBS, "jobs"], [{ type: "set_left_tab", tab: "jobs" }, "jobs"], [{ type: "set_focus", widget: "jobs:new" }, "jobs"], [SERVICES, "services"]] as const) {
        const { core, seen, leave } = await pages({ atlas_open: true });
        await go(id);
        expect([id, seen()]).toEqual([id, id]);
        await core(way);
        expect([id, way, seen(), store.getState().ui.atlas_open]).toEqual([id, way, there, false]);
        await leave();
        await core({ type: "set_left_tab", tab: "sessions" });
        expect([id, way, seen()]).toEqual([id, way, ""]);
      }
    }
  });

  test("a page over Jobs or Services does not leave that under it", async () => {
    const asks: [string, (core: any) => any][] = [
      ["memory", (core) => core({ type: "set_focus", widget: "atlas:memory" })],
      ["", (core) => core({ type: "set_home", open: true })],
      // the keyboard is the palette's, and Atlas does not take it
      ["inbox", async (core) => (await core({ type: "set_focus", widget: "palette" }), setUi({ atlas_open: true, atlas_tab: "inbox" }), settle())],
      ["log", async () => (setUi({ atlas_open: true, atlas_tab: "log" }), settle())],
    ];
    for (const [id, ask] of asks) {
      for (const [ui, way, there] of [[{ jobs_open: true }, JOBS, "jobs"], [{}, JOBS, "jobs"], [{}, SERVICES, "services"]] as const) {
        const { core, seen } = await pages(ui);
        if (!("jobs_open" in ui)) await core(way);
        expect(seen()).toBe(there);
        await ask(core);
        expect([id, ui, seen(), !!store.getState().ui.jobs_open]).toEqual([id, ui, id, false]);
        // the same way back works again: the core has something to change
        await core(way);
        expect([id, ui, seen()]).toEqual([id, ui, there]);
      }
    }
    for (const ui of [{ jobs_open: true }, {}]) {
      const { core, seen } = await pages(ui);
      if (!ui.jobs_open) await core(JOBS);
      await core(SERVICES);
      expect([ui, seen()]).toEqual([ui, "services"]);
      await core(JOBS);
      expect([ui, seen()]).toEqual([ui, "jobs"]);
    }
  });

  test("a focus the core gave to a new job is not taken back by a page that had asked for its own", async () => {
    answers.set_focus = () => new Promise(() => {}); // Atlas's claim is on its way
    await atlas("memory");
    slice("navigation", { focus_widget: "jobs", focus_target: "new", left_tab: "jobs" });
    await settle();
    expect([isClosed(), everything]).toEqual([true, [{ type: "set_focus", widget: "atlas:memory" }]]);
  });

  test("Fleet and Usage are over Jobs, which stays as it is", async () => {
    for (const widget of ["fleet", "usage"]) {
      const { core, seen } = await pages({ jobs_open: true });
      await core({ type: "set_focus", widget });
      expect([widget, seen(), store.getState().ui.jobs_open]).toEqual([widget, "jobs", true]);
    }
  });

  test("a panel's way to Jobs, then Atlas's chat: neither is over its terminal", async () => {
    for (const home of [false, true]) {
      const { core, seen } = await pages({ atlas_open: true });
      if (home) await go("chat");
      setUi({ atlas_open: true });
      await settle();
      await press("atlas-back");
      setUi({ jobs_open: true });
      await settle();
      expect([seen(), store.getState().ui.jobs_open]).toEqual(["jobs", true]);
      await core({ type: "set_focus", widget: "atlas:chat" });
      expect([seen(), store.getState().atlas.open, store.getState().ui.jobs_open, store.getState().ui.atlas_open]).toEqual(["", true, false, false]);
      await core(JOBS);
      expect(seen()).toBe("jobs");
      await core({ type: "set_focus", widget: "atlas:chat" });
      expect(seen()).toBe("");
    }
  });
});

describe("Inbox", () => {
  test("Atlas's status and safety, and each thing that waits", async () => {
    await atlas("inbox");
    expect(texts()).toEqual(expect.arrayContaining(["Its chat is open", "opus", "Balanced", "Run the linter", "notes", "bench", "Tidy", "codex · install"]));
    expect(texts()).not.toContain("native");
    expect(control("atlas-tabs").args[2]).toEqual([0, 6, 0, 0]);
    await press("atlas-restart");
    await press("inbox-undo");
    await press("draft-use-notes");
    await press("draft-archive-notes");
    await press("mod-off-tidy");
    await press("rule-use-o1");
    await press("rule-remove-o1");
    expect(take()).toEqual([
      { type: "restart_session", session: 9, tab_id: 91 }, { type: "ledger_undo", change_id: 12 }, { type: "skill_graduate", name: "notes", expected_version: 2 }, { type: "skill_write", op: "archive", name: "notes", expected_version: 2 },
      { type: "mod_disable", id: "tidy" }, { type: "harness_overlay_approve", overlay_id: "o1" }, { type: "harness_overlay_remove", overlay_id: "o1" },
    ]);
    slice("atlas", { inbox: { items: [] }, mods: {}, undo: {} });
    slice("settings", { skills: [], harness_overlays: [] });
    expect(texts()).toContain("Nothing waits for you");
  });

  test("a, d and x answer the proposal that is read, and only that one", async () => {
    await atlas("inbox");
    const key = async (keystroke: string) => {
      last(draw().find((one) => last(one, "on_key_down"))!, "on_key_down")({ keystroke }, cx);
      await settle();
    };
    for (const one of ["a", "d", "x"]) await key(one);
    expect(take()).toEqual([]);
    await press("proposal-read-p1");
    expect([focused, texts().includes("+ lint")]).toEqual([1, true]);
    slice("atlas", { unread: 3 }); // a refresh leaves it open
    expect(texts()).toContain("+ lint");
    for (const one of ["a", "d", "x", "cmd-a", "z"]) await key(one);
    expect(take()).toEqual([{ type: "proposal_approve", id: "p1" }, { type: "proposal_dismiss", id: "p1", remember: true }, { type: "proposal_dismiss", id: "p1" }]);
    slice("atlas", { inbox: { items: [{ id: "p2", kind: "customization", summary: "Use tabs" }] } });
    await key("a");
    expect(take()).toEqual([]);
  });

  test("a skill's files are looked at before they are trusted, or left for later", async () => {
    await atlas("inbox");
    await press("files-trust-bench");
    expect(take()).toEqual([]);
    expect(texts().some((text) => text.includes("skills/bench/SKILL.md"))).toBe(true);
    await press("files-trust-bench");
    expect(take()).toEqual([{ type: "skill_trust_assets", name: "bench" }]);
    await press("files-later-bench");
    expect(texts()).not.toContain("bench");
  });

  test("a link to Settings closes the page", async () => {
    await atlas("inbox");
    await press("proposal-link-p1");
    expect([isClosed(), everything.at(-1)]).toEqual([true, { type: "set_focus", widget: "settings:safety" }]);
  });
});

describe("Activity & Audit", () => {
  test("newest first, filtered by kind and words, with who did it", async () => {
    await atlas("log");
    expect(rows()).toEqual(["Added the lint rule", "Small commits", "Adopted bench"]);
    expect(texts()).toEqual(expect.arrayContaining(["atlas", "user", "claude", "2025-12-20 · 03:06 UTC"]));
    await choose("log-kind", 3);
    expect(rows()).toEqual(["Small commits"]);
    await choose("log-kind", 0);
    panel.pages.log.search.set_value("agents.md");
    expect(rows()).toEqual(["Added the lint rule"]);
    panel.pages.log.search.set_value("");
    await press("log-dismissed");
    expect(rows()).toEqual(["Use spaces"]);
  });

  test("undo one, undo since after a question, restore, and check the files", async () => {
    rig.answers = { ledger_check: { checked: 4, out_of_band: [{ id: "tidy", missing: true }] }, ledger_undo: { undone: 2, skipped: [] } };
    await atlas("log");
    await press("log-undo");
    await press("log-since");
    expect(take()).toEqual([{ type: "ledger_undo", change_id: 12 }]);
    await modal("ConfirmModal", "on_confirm");
    expect([take(), toasts]).toEqual([[{ type: "ledger_undo", since_ts: NOW }], ["2 changes undone."]]);
    await row("Small commits");
    expect(control("log-undo")).toBeUndefined();
    await row("Adopted bench");
    await press("log-restore");
    await press("log-check");
    expect(texts()).toContain("Changed outside Deckhand: tidy (missing)");
    await press("log-verdict");
    expect(take()).toEqual([{ type: "adoption_restore", id: "ad1" }, { type: "ledger_check" }]);
  });

  test("Atlas leaves when switching to Mods or focusing a non-Home session, without undoing Mods or breaking Home", async () => {
    // A page stays when Home becomes the session under it
    await open(Atlas, { atlas_open: true }, { atlas: { ...VIEWS().atlas, open: true }, sessions: { current: 1, open: [{ id: 1 }, { id: 9, home: true }] } });
    slice("sessions", { current: 9, open: [{ id: 1 }, { id: 9, home: true }] });
    await settle();
    expect(panel.on).toBe("inbox");

    // Switching to Mods must NOT send set_left_tab("sessions") behind Mods
    await atlas("memory");
    take();
    setUi({ mods_open: true });
    await settle();
    expect(take().filter((c) => c.type === "set_left_tab")).toEqual([]);
    expect(store.getState().ui.atlas_open).toBe(false);

    // Focusing a regular session leaves Atlas
    await atlas("memory");
    expect(store.getState().ui.atlas_open).toBe(true);
    slice("sessions", { current: 42, open: [{ id: 42 }] });
    await settle();
    expect(store.getState().ui.atlas_open).toBe(false);
  });

  test("early Close on optimistic Jobs cancels set_left_tab and ignores intermediate all_jobs echo", async () => {
    let finishCancel!: (v: any) => void;
    answers.set_left_tab = () => new Promise((r) => (finishCancel = r));
    await open(Jobs, { jobs_open: true, jobs_pending: true }, { navigation: { left_tab: "sessions" } });
    expect(isClosed()).toBe(false);
    await press("jobs-close");
    expect(take()).toEqual([{ type: "set_left_tab", tab: "sessions", keep_layout: true }]);
    // Core echoes the original optimistic all_jobs before our cancel runs
    slice("navigation", { left_tab: "all_jobs" });
    expect(isClosed()).toBe(true);
    slice("navigation", { left_tab: "sessions" });
    finishCancel({ ok: true });
    await settle();
    expect(isClosed()).toBe(true);
  });
});
