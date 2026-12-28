// Atlas's pages, and which page is over which. (What draws them: atlas_core.ts. The memory page: memory.test.ts.)
import { describe, expect, test } from "bun:test";
import { last, STATES } from "./load";
import {
  change, CHANGES, choose, control, controls, core, cx, decide, draw, focused, front, go, goes, HASH, isClosed, isOff, key, LATER, mod, named, NOW, open, page, panel, press, proposal, put, ran, READS, redrawn, refuse, row, rows, says, SEEN, sent, settle, setUi, show, skill, start, store, take, TABS, texts, toasts,
} from "./atlas_core";

const asked = () => store.getState().ui.atlas_open;
const OFF = { core: { state: "reconnecting" } }, ON = { core: { state: "connected" } };

describe("Atlas opens and closes", () => {
  test("for each that asks for one of its pages, on that page", async () => {
    const asks: [object, string | undefined, string][] = [
      [{ atlas_open: true }, undefined, "inbox"], [{ atlas_open: true, atlas_tab: "log" }, undefined, "log"], [{ atlas_open: true, atlas_tab: "no such tab" }, undefined, "inbox"],
      [{}, "atlas", "inbox"], [{}, "atlas:inbox", "inbox"], [{}, "atlas:memory", "memory"], [{}, "atlas:log", "log"],
    ];
    for (const [ui, focus, shown] of asks) {
      await start(ui, { navigation: { focus } });
      expect([ui, focus, page()]).toEqual([ui, focus, shown]);
      await press("atlas-back");
      expect([page(), asked(), store.getState().views.navigation?.focus]).toEqual(["", false, undefined]);
    }
  });

  test("what is under the page hears nothing of the mouse; its bar has the way to look at the window's parts", async () => {
    await open("inbox");
    let kept = 0;
    const heard = draw()[0].calls.filter(({ name }) => /^on_(mouse|scroll)/.test(name));
    for (const { args } of heard) args.at(-1)({}, { stop_propagation: () => void kept++ });
    expect([heard.map(({ name, args }) => (args.length > 1 ? `${name} ${args[0]}` : name)), kept]).toEqual([["on_mouse_down left", "on_mouse_down right", "on_scroll_wheel"], 3]);
    await press("atlas-inspect-ui");
    expect(ran).toEqual(["inspect_ui"]);
  });

  test("Services, Fleet and Usage are not its pages: it does not open for them", async () => {
    expect(TABS.map(([, name]: string[]) => name)).toEqual(["Inbox", "Memory", "Activity & Audit"]);
    for (const views of [{ navigation: { focus: "fleet" } }, { navigation: { focus: "usage" } }, { navigation: { focus: "services" } }, { desk: { left_tab: "services" } }]) {
      await start({}, views);
      expect([views, isClosed(), sent]).toEqual([views, true, []]);
    }
    // nor does it go for a window over it, where it is open
    for (const focus of ["fleet", "usage"]) {
      await open("log");
      sent.length = 0;
      await goes("view.focus", { widget: focus });
      expect([focus, page(), sent]).toEqual([focus, "log", []]);
    }
  });

  test("closed, it is an empty box: nothing the core says draws it, and it asks for nothing", async () => {
    await start();
    await show({ atlas: { unread: 7, last_change: "chg_40" }, attention: { proposals: 9 }, library: { skills: [] }, desk: { session: "ses_2" } });
    expect([isClosed(), redrawn, sent]).toEqual([true, 0, []]);
    // and open, what moves all the time does not either
    await open("inbox");
    redrawnFrom();
    await show({ agents: { agt_1: { ...SEEN.agents.agt_1, activity: { state: "working" } } }, projects: { prj_1: { ...(SEEN.projects as any).prj_1, mark: "working" } } });
    expect(redrawnFrom()).toBe(0);
  });

  test("closing takes back only what is there to take back", async () => {
    await start({ atlas_open: true }, { navigation: { focus: "palette" } });
    sent.length = 0;
    await press("atlas-back");
    expect(sent).toEqual([]);
    await start({}, { navigation: { focus: "atlas:inbox" }, desk: { atlas_open: true } });
    sent.length = 0;
    await press("atlas-back");
    expect(sent).toEqual([{ type: "view.focus", widget: "" }, { type: "atlas.show", open: false }]);
  });

  test("the last that asked chooses the page, and the core's focus follows it", async () => {
    await start({}, { navigation: { focus: "atlas:inbox" } });
    const claims = () => sent.splice(0).filter(({ type }) => type === "view.focus").map(({ widget }) => widget);
    core.on("view.focus", () => ({})); // (the core tells of it only later)
    await go("memory");
    expect([page(), claims()]).toEqual(["memory", ["atlas:memory"]]);
    await go("log");
    await goes("view.focus", { widget: "atlas:memory" }); // its own, told late
    expect(page()).toBe("log");
    await goes("view.focus", { widget: "atlas:log" });
    expect([page(), claims()]).toEqual(["log", ["atlas:log"]]);
    await goes("view.focus", { widget: "atlas:inbox" }); // the user's, from the menu
    expect(page()).toBe("inbox");
    setUi({ atlas_tab: "memory" });
    await settle();
    expect(page()).toBe("memory");
  });

  test("the keyboard that is another's is not taken", async () => {
    await start({ atlas_open: true }, { navigation: { focus: "palette" } });
    expect([page(), sent.filter(({ type }) => type === "view.focus")]).toEqual(["inbox", []]);
  });

  test("Home is its chat, whatever page was there before; a page shows when it is asked for", async () => {
    await start({}, { desk: { atlas_open: true } });
    expect([page(), sent]).toEqual(["", []]); // ⌘J: nothing takes the keyboard from its terminal
    setUi({ atlas_open: true });
    await settle();
    expect(page()).toBe("inbox");
    await go("chat");
    expect([page(), sent.at(-1), store.getState().views.desk?.atlas_open]).toEqual(["", { type: "atlas.show", open: true }, true]);
    await goes("atlas.show", { open: false });
    setUi({ atlas_open: true, atlas_tab: "memory" });
    await settle();
    expect(page()).toBe("memory");
    await goes("atlas.show", { open: true }); // ⌘J, over a page that is there without Home
    expect([page(), asked()]).toEqual(["", false]);
  });

  test("the tab the core keeps for a page is that page, and its chat is there without it", async () => {
    const focuses = () => sent.splice(0).filter(({ type }) => type === "tab.focus").map(({ tab }) => tab);
    await start({}, { desk: { atlas_open: true } });
    for (const [i, [id]] of TABS.entries()) {
      await front(`tab_${91 + i}`); // ⌘2, or the next tab
      expect(page()).toBe(id);
    }
    sent.length = 0;
    await front("tab_99");
    expect([page(), focuses()]).toEqual(["", []]);
    // a page over that shell, and Chat is the chat, not the shell under the page
    setUi({ atlas_open: true, atlas_tab: "log" });
    await settle();
    expect(page()).toBe("log");
    await go("chat");
    expect([page(), focuses()]).toEqual(["", ["tab_90"]]);
    // a notification's way to a tab that is not a page, also the one that was left in front, and with a page over the work: that tab
    for (const [left, atlas_open] of [["tab_99", false], ["tab_99", true], ["tab_90", true]] as const) {
      await goes("atlas.show", { open: false });
      await front(left);
      setUi({ atlas_open });
      await settle();
      sent.length = 0;
      put({ desk: { atlas_open: true }, navigation: { focus: undefined } });
      await front("tab_99");
      expect([left, page(), focuses()]).toEqual([left, "", []]);
    }
    // away with a page in front, and ⌘J: the chat; to a page's tab from elsewhere: that page
    await front("tab_92");
    await goes("atlas.show", { open: false });
    sent.length = 0;
    await goes("atlas.show", { open: true });
    expect([page(), focuses()]).toEqual(["", ["tab_90"]]);
    await goes("atlas.show", { open: false });
    put({ desk: { atlas_open: true } });
    await front("tab_92");
    expect(page()).toBe("memory");
  });

  test("the core's way to the chat never shows the page, before Home is there or after", async () => {
    await start({}, { navigation: { focus: "atlas:chat" } });
    expect([page(), sent, store.getState().views.desk?.atlas_open]).toEqual(["", [{ type: "view.focus", widget: "" }, { type: "atlas.show", open: true }], true]);
  });

  test("⌘J is the chat each time, and goes back; its bar and the core have ways from a page to it", async () => {
    for (const [way, chat] of [["its bar", () => go("chat")], ["the core's way", () => goes("view.focus", { widget: "atlas:chat" })]] as const) {
      const there = () => [page(), store.getState().views.desk?.atlas_open, store.getState().views.navigation?.focus];
      await start();
      for (let i = 0; i < 2; i++) {
        await goes("atlas.show", { open: true });
        expect([way, there()]).toEqual([way, ["", true, undefined]]);
        setUi({ atlas_open: true });
        await settle();
        expect([way, there()]).toEqual([way, ["inbox", true, "atlas:inbox"]]);
        await chat();
        expect([way, there()]).toEqual([way, ["", true, undefined]]);
        await goes("atlas.show", { open: false });
        expect([way, there()]).toEqual([way, ["", false, undefined]]);
      }
    }
  });

  test("a page opened from its bar goes with Home, also when no session comes after it", async () => {
    for (const session of [undefined, "ses_9"]) {
      await start({}, { desk: { atlas_open: true, session: "ses_9" } });
      setUi({ atlas_open: true, atlas_tab: "memory" });
      await settle();
      expect([page(), asked()]).toEqual(["memory", true]);
      await show({ desk: { atlas_open: false, session }, navigation: { focus: undefined } });
      expect([session, page(), asked()]).toEqual([session, "", false]);
      await goes("atlas.show", { open: true });
      expect(page()).toBe("");
    }
  });

  test("a chat that does not start is said, and the page is not lost", async () => {
    await open("memory");
    core.on("atlas.show", () => refuse("not_installed", "There is no pi."));
    await go("chat");
    expect([page(), toasts]).toEqual(["memory", ["There is no pi."]]);
    // unless the user went on before that was known
    core.on("atlas.show", () => LATER);
    await go("chat");
    await goes("view.left_tab", { tab: "all_jobs" });
    setUi({ atlas_open: true, atlas_tab: "log" });
    await settle();
    core.finish(core.running("atlas.show"), refuse("not_installed", "There is no pi."));
    await settle();
    expect([page(), toasts.length]).toEqual(["log", 2]);
  });

  test("no state and no id is in two places on any page, through every switch", async () => {
    await open("inbox");
    for (const id of ["inbox", "memory", "log", "memory", "inbox", "log", "inbox", "log"]) {
      await go(id);
      const states = draw().flatMap((one) => [one.args, ...one.calls.map((call) => call.args)].flat()).filter((value) => STATES.includes(value?.kind));
      const ids = controls().map((one) => one.args[0]);
      expect([id, page(), states.length - new Set(states).size, ids.length - new Set(ids).size]).toEqual([id, id, 0, 0]);
    }
    expect(texts()).toContain("Two copies of the notes");
  });

  test("whatever is pressed on any page is a command the core has", async () => {
    const [all, pressed] = [new Set<string>(), new Set<string>()];
    for (const [tab, prepare] of [["inbox", null], ["inbox", "proposal-read-prop_1"], ["inbox", "files-trust-bench"], ["log", null], ["log", "log-dismissed"]] as const) {
      const again = async () => (await open(tab, { desk: { left_tab: "jobs" } }), prepare && (await press(prepare)));
      await again();
      for (const [id, label] of controls().filter((one) => /Button$/.test(one.component)).map((one) => [one.args[0], last(one, "label")]).filter((one) => !pressed.has(one.join()))) {
        pressed.add([id, label].join());
        await again();
        if (isOff(id)) continue;
        await press(id); // (`settle` fails for one that the protocol does not have)
        if (named("ConfirmModal").some((one) => one.args[0].is_open())) await decide(true);
        for (const { type } of sent) all.add(type);
      }
    }
    expect([...all].sort()).toEqual([
      ...["agent.restart", "agent.rule.approve", "agent.rule.list", "agent.rule.reject", "atlas.pick_model", "atlas.show", "ledger.check", "ledger.list", "ledger.undo", "library.adoptions"],
      ...["plugin.disable", "proposal.approve", "proposal.dismiss", "proposal.rejected", "proposal.restore", "skill.graduate", "skill.trust", "skill.write", "view.focus", "view.left_tab"],
    ]);
  });

  test("without a link the pages stay as they were, say so, and send nothing", async () => {
    await start({ ...OFF, atlas_open: true });
    expect([page(), says("Not connected"), isOff("draft-use-notes"), isOff("mod-off-tidy"), isOff("proposal-dismiss-prop_1"), isOff("atlas-restart"), says("Not read yet: setup rules.")]).toEqual(["inbox", true, true, true, true, true, true]);
    await press("proposal-read-prop_1");
    await key("a");
    await go("log");
    expect([page(), sent, toasts, isOff("log-check")]).toEqual(["log", [], [], true]);
    expect(named("ListDetailShell").map((one) => last(one, "empty_list"))).toEqual(["Not read yet"]);
    // it is back: what was not read is
    setUi(ON);
    await settle();
    expect([says("Not connected"), rows().length]).toEqual([false, 4]);
  });
});

let seen = 0;
/** How often it was drawn since this was asked last. */
const redrawnFrom = () => ((n) => ((seen = redrawn), n))(redrawn - seen);

describe("Atlas over Jobs and Services", () => {
  test("from every page, the core's way to Jobs, Services, Mods or a new job closes it", async () => {
    for (const [id] of TABS) {
      for (const [type, args] of [["view.left_tab", { tab: "all_jobs" }], ["view.left_tab", { tab: "jobs" }], ["view.left_tab", { tab: "services" }], ["view.left_tab", { tab: "plugins" }], ["view.focus", { widget: "services" }]] as const) {
        await open(id);
        expect(page()).toBe(id);
        take();
        await goes(type, args);
        expect([id, args, page(), asked(), take()]).toEqual([id, args, "", false, []]); // and it takes nothing back from them
      }
    }
  });

  test("a page over Jobs or Services does not leave that under it, and neither does its chat", async () => {
    for (const left_tab of ["jobs", "all_jobs", "services"]) {
      await start({}, { desk: { left_tab }, navigation: { focus: "palette" } });
      setUi({ atlas_open: true });
      await settle();
      expect([page(), store.getState().views.desk?.left_tab, take()]).toEqual(["inbox", "sessions", [{ type: "view.left_tab", tab: "sessions", keep_layout: true }]]);
    }
  });

  test("a focus the core gave to a new job is not taken back by a page that had asked for its own", async () => {
    await start();
    core.on("view.focus", () => LATER); // Atlas's claim is on its way
    setUi({ atlas_open: true, atlas_tab: "memory" });
    await settle();
    await show({ navigation: { focus: "jobs:new" }, desk: { left_tab: "jobs" } });
    expect([isClosed(), sent.map(({ widget }) => widget)]).toEqual([true, ["atlas:memory"]]);
  });
});

describe("Inbox", () => {
  test("Atlas's status and safety, and each thing that waits", async () => {
    await open("inbox");
    expect(texts()).toEqual(expect.arrayContaining(["Its chat is open", "opus", "Balanced", "Run the linter", "notes", "bench", "Tidy", "Claude Code · install", "Minimum version: 1.2", "Fix the sidebar", "website, Claude Code · AGENTS.md", "It says to use spaces now."]));
    expect([says("Claude Code · plugin"), texts().includes("old"), texts().includes("off")]).toEqual([false, false, false]);
    expect(control("atlas-tabs").args[2]).toEqual([0, 6, 0, 0]);
    for (const id of ["atlas-restart", "draft-use-notes", "draft-archive-notes", "mod-off-tidy", "rule-use-rule_1", "rule-remove-rule_1"]) {
      await press(id);
      if (id === "mod-off-tidy") await decide(true);
    }
    expect(take()).toEqual([
      { type: "agent.restart", which: { kind: "one", agent: "agt_9" } }, { type: "skill.graduate", skill: "notes", version: 2 }, { type: "skill.write", op: "archive", skill: "notes", version: 2 },
      { type: "plugin.disable", which: { plugin: "tidy" } }, { type: "agent.rule.approve", rule: "rule_1" }, { type: "agent.rule.reject", rule: "rule_1" },
    ]);
    await show({ atlas: { agent: undefined, tab: undefined } });
    await press("atlas-start");
    expect([take(), texts().includes("Not started")]).toEqual([[{ type: "atlas.start" }], true]);
  });

  test("rejecting a mod requires confirmation for the version reviewed", async () => {
    await open("inbox");
    await press("mod-off-tidy");
    expect(take()).toEqual([]);
    await decide(false);
    expect(take()).toEqual([]);
    await press("mod-off-tidy");
    await show({ plugins: mod("tidy", "waiting_for_review", { package: HASH }) });
    await decide(true);
    expect([take(), toasts]).toEqual([[], ["The mod changed. Review it again."]]);
  });

  test("narrow Inbox keeps status reachable and Compare tools opens Settings", async () => {
    await open("inbox");
    last(named("div").find((one) => last(one, "id") === "atlas-bar"), "on_size_change")({ width: 366 }, cx);
    expect(control("atlas-restart")).toBeUndefined();
    await press("inbox-status");
    expect(control("atlas-restart")).toBeDefined();
    await press("inbox-back");
    await go("log");
    await row("Small commits");
    expect(says("cannot be undone by itself")).toBe(true);
    await press("log-back");
    await press("log-tools");
    expect(sent.at(-1)).toEqual({ type: "view.focus", widget: "settings_tools" });
  });

  test("not read, not readable, and nothing there are three things", async () => {
    core.on("agent.rule.list", () => refuse("internal"));
    await open("inbox", { atlas: undefined, library: { refreshing: true }, plugins: undefined, attention: undefined, settings: undefined });
    expect([says("Not read yet: proposals, skills, plugins."), texts().includes("No pending reviews"), control("atlas-restart"), texts().filter((text) => text === "Not read yet").length]).toEqual([true, false, undefined, 2]);
    const none = { atlas: { proposals: [] }, library: { skills: [], refreshing: false }, plugins: undefined, attention: { proposals: 0 } };
    await open("inbox", { ...none, atlas: { proposals: [], proposals_problem: "proposals.json is cut off." } });
    expect([texts().includes("Couldn’t load proposals: proposals.json is cut off."), texts().includes("No pending reviews")]).toEqual([true, false]);
    core.on("agent.rule.list", () => refuse("internal", "It broke."));
    await show({ atlas: { proposals_problem: undefined }, plugins: {}, attention: { proposals: 1 } });
    expect([texts().includes("The setup rules could not be read: It broke."), texts().includes("Claude Code · install")]).toEqual([true, true]); // the last ones stay
    core.on("agent.rule.list", () => ({ rules: [] }));
    await show({ attention: { proposals: 0 } });
    expect([texts().includes("No pending reviews"), says("could not be read")]).toEqual([true, false]);
  });

  test("a, d and x answer the proposal that is read, and only that one", async () => {
    await open("inbox");
    for (const one of ["a", "d", "x"]) await key(one);
    expect(take()).toEqual([]);
    await press("proposal-read-prop_1");
    expect([focused, texts().includes("+ lint"), texts().includes("Seen in 3 sessions"), texts().includes("Like: Use tabs"), texts().includes("Runs library.instructions_set")]).toEqual([1, true, true, true, true]);
    await show({ atlas: { unread: 3 } }); // a refresh leaves it open
    expect(texts()).toContain("+ lint");
    for (const one of ["a", "d", "x", "cmd-a", "z"]) await key(one);
    expect(take()).toEqual([{ type: "proposal.approve", proposal: "prop_1" }, { type: "proposal.dismiss", proposal: "prop_1", remember: true }, { type: "proposal.dismiss", proposal: "prop_1" }]);
    await show({ atlas: { proposals: [proposal("prop_2", "Use tabs")] } });
    await key("a");
    expect(take()).toEqual([]);
  });

  test("the Inbox actions follow the proposal being read and its selected scope", async () => {
    await open("inbox");
    const selected = () => store.getState().ui.atlas_proposal;
    await press("proposal-read-prop_1");
    expect(selected()).toEqual({ proposal: "prop_1" });
    await choose("proposal-scope-prop_1", 1);
    expect(selected()).toEqual({ proposal: "prop_1", scope: { harnesses: ["claude"] } });
    await press("proposal-read-prop_1");
    expect(selected() ?? null).toBeNull();
    await press("proposal-read-prop_2");
    await press("atlas-back");
    expect(selected() ?? null).toBeNull();
  });

  test("one can be approved for another scope than it was proposed with; its harnesses stay", async () => {
    await open("inbox");
    await press("proposal-read-prop_1");
    const id = "proposal-scope-prop_1";
    expect(control(id).args[1]).toEqual(["As proposed", "Every project", "Only deckhand"]);
    for (const at of [1, 2]) (await choose(id, at), await press("proposal-approve-prop_1"));
    expect(take()).toEqual([{ type: "proposal.approve", proposal: "prop_1", scope: { harnesses: ["claude"] } }, { type: "proposal.approve", proposal: "prop_1", scope: { harnesses: ["claude"], projects: ["prj_1"] } }]);
    await show({ desk: { session: "ses_2" } }); // what it says is what is sent, wherever the user is by then
    await press("proposal-approve-prop_1");
    expect(take()).toEqual([{ type: "proposal.approve", proposal: "prop_1", scope: { harnesses: ["claude"], projects: ["prj_1"] } }]);
    // another one starts as it was proposed
    await choose(id, 1);
    await press("proposal-read-prop_2");
    expect(control("proposal-scope-prop_2").args[1]).toEqual(["As proposed", "Only website"]);
    await press("proposal-approve-prop_2");
    expect(take()).toEqual([{ type: "proposal.approve", proposal: "prop_2" }]);
  });

  test("an answer is sent once, a refusal leaves the card, and the last approval can be taken back", async () => {
    await open("inbox");
    await press("proposal-read-prop_1");
    core.on("proposal.approve", () => LATER);
    await key("a");
    await key("a");
    await key("d");
    expect([take(), isOff("proposal-approve-prop_1"), isOff("proposal-dismiss-prop_1"), isOff("proposal-dismiss-prop_2")]).toEqual([[{ type: "proposal.approve", proposal: "prop_1" }], true, true, false]);
    core.finish(core.running("proposal.approve"), refuse("stale", "AGENTS.md changed since."));
    await settle();
    expect([toasts, isOff("proposal-approve-prop_1"), control("inbox-undo")]).toEqual([["AGENTS.md changed since."], false, undefined]);
    core.on("proposal.approve", ({ proposal }) => (put({ atlas: { last_change: "chg_13" } }), { proposal, change: "chg_13", warning: "Codex reads it at its next start." }));
    await key("a");
    expect(toasts.at(-1)).toBe("Codex reads it at its next start.");
    core.on("ledger.undo", () => ({ undone: [], skipped: [], conflict: { target: "AGENTS.md", why: "You edited it.", before: HASH, by_agent: HASH, now: HASH } }));
    take();
    await press("inbox-undo");
    expect([take(), toasts.at(-1)]).toEqual([[{ type: "ledger.undo", what: { kind: "change", change: "chg_13" } }], "AGENTS.md was changed since, so nothing was undone. You edited it."]);
    await show({ atlas: { last_change: "chg_14" } }); // it is no longer the last one
    expect(control("inbox-undo")).toBeUndefined();
  });

  test("only what this window may send can be pressed", async () => {
    await open("inbox", { actions: { can: ["proposal.dismiss", "skill.write", "view.focus", ...READS] } });
    await press("proposal-read-prop_1");
    expect(["proposal-approve-prop_1", "proposal-dismiss-prop_1", "draft-use-notes", "draft-archive-notes", "mod-off-tidy", "atlas-restart"].map(isOff)).toEqual([true, false, true, false, true, true]);
    await key("a");
    expect(take()).toEqual([]);
  });

  test("a skill's files are looked at before they are trusted, or left for later", async () => {
    await open("inbox");
    await press("files-trust-bench");
    expect([take(), says("/me/skills/bench/SKILL.md")]).toEqual([[], true]);
    // others came since: they were not looked at
    const files = (hash: string) => ({ library: { skills: [skill("bench", { version: 4, files: { count: 3, bytes: 99, trusted: false, changed: true, hash } })] } });
    await show(files("ef".repeat(32)));
    expect(says("Check the files beside")).toBe(false);
    await press("files-trust-bench");
    core.on("skill.trust", () => ({ trusted: [], failed: [{ skill: "bench", why: "run.sh changed just now." }] }));
    await press("files-trust-bench");
    expect([take(), toasts]).toEqual([[{ type: "skill.trust", which: { skill: "bench" }, files: "ef".repeat(32) }], ["run.sh changed just now."]]);
    await press("files-later-bench");
    expect([texts().includes("bench"), control("atlas-tabs").args[2]]).toEqual([false, [0, 5, 0, 0]]);
    await show(files(HASH)); // those were left, not these
    expect(texts()).toContain("bench");
  });

  test("a link to Settings closes the page", async () => {
    await open("inbox");
    await press("proposal-link-prop_1");
    expect([isClosed(), sent.at(-1)]).toEqual([true, { type: "view.focus", widget: "settings:safety" }]);
  });
});

describe("Activity & Audit", () => {
  test("newest first, filtered by kind and words, with who did it", async () => {
    await open("log");
    expect(rows()).toEqual(["Added the lint rule", "Small commits", "Give claude", "Adopted bench"]);
    expect(texts()).toEqual(expect.arrayContaining(["atlas", "user", "claude", "unknown", "Undone", "2025-12-20 · 03:06 UTC"]));
    for (const [kind, found] of [[3, "Small commits"], [5, "Give claude"], [2, "Adopted bench"]] as const) {
      await choose("log-kind", kind);
      expect(rows()).toEqual([found]);
    }
    await choose("log-kind", 0);
    panel.pages.log.search.set_value("agents.md");
    expect(rows()).toEqual(["Added the lint rule"]);
    panel.pages.log.search.set_value("");
    await press("log-dismissed");
    expect(rows()).toEqual(["Use spaces"]);
    take();
    await press("log-allow");
    expect(take()).toEqual([{ type: "proposal.restore", rejection: "rej_1" }]);
  });

  test("undo one, undo since after a question, restore, and check the files", async () => {
    await open("log");
    core.on("ledger.undo", () => ({ undone: ["chg_12", "chg_11"], skipped: ["claude's own"] }));
    core.on("ledger.check", () => ({ checked: 4, changed_outside: [{ path: "tidy", kind: "plugin", expected: HASH }], unreadable: ["notes"] }));
    await press("log-undo");
    await press("log-since");
    expect(says("Changes that can’t be undone are skipped")).toBe(true);
    expect(take()).toEqual([{ type: "ledger.undo", what: { kind: "change", change: "chg_12" } }]);
    await decide(false);
    expect(take()).toEqual([]);
    await press("log-since");
    await decide(true);
    expect([take(), toasts]).toEqual([[{ type: "ledger.undo", what: { kind: "since", since: NOW } }], ["2 changes undone, 1 left as they are."]]);
    await row("Small commits");
    expect([control("log-undo"), texts().includes("This change cannot be undone by itself.")]).toEqual([undefined, true]);
    await row("Adopted bench");
    await press("log-restore");
    await press("log-check");
    expect(texts()).toEqual(expect.arrayContaining(["Changed outside Deckhand: tidy (missing)", "Could not be read: notes"]));
    await press("log-verdict");
    expect([take(), says("Changed outside Deckhand")]).toEqual([[{ type: "library.adoption_restore", backup: "adopt_1" }, { type: "ledger.check" }], false]);
  });

  test("it is read again when something changed, as far back as it was, and only the last answer counts", async () => {
    await start({ atlas_open: true, atlas_tab: "log" });
    const lists = () => sent.splice(0).filter(({ type }) => type === "ledger.list");
    expect(lists()).toEqual([{ type: "ledger.list", limit: 100 }]);
    core.on("ledger.list", ({ after }) => ({ changes: after ? [change(1, { summary: "Older" })] : CHANGES, ...(!after && { after: "chg_10" }) }) as any);
    await show({ atlas: { last_change: "chg_13" } });
    await press("log-older");
    expect([rows().at(-2), rows().at(-1), control("log-older"), lists()]).toEqual(["Adopted bench", "Older", undefined, [{ type: "ledger.list", limit: 100 }, { type: "ledger.list", after: "chg_10", limit: 100 }]]);
    core.on("ledger.list", () => LATER);
    await show({ atlas: { last_change: "chg_14" } });
    await show({ atlas: { last_change: "chg_15" } });
    const [first, second] = core.runningAll("ledger.list");
    core.finish(second, { changes: [change(12, { summary: "The new one" })] } as any);
    core.finish(first, { changes: [change(12, { summary: "The old one" })] } as any);
    await settle();
    expect(rows()).toEqual(["The new one", "Adopted bench"]);
    // one that fails leaves what was read, and says so
    core.on("ledger.list", () => refuse("internal", "The disk is slow."));
    await show({ atlas: { last_change: "chg_16" } });
    expect([rows()[0], texts().includes("The disk is slow.")]).toEqual(["The new one", true]);
  });

  test("not read, not readable, and none are three things; a check belongs to the visit that asked for it", async () => {
    const empty = () => last(named("ListDetailShell")[0], "empty_list");
    await start();
    core.on("ledger.list", () => LATER);
    core.on("library.adoptions", () => ({ backups: [] }));
    core.on("ledger.check", () => LATER);
    setUi({ atlas_open: true, atlas_tab: "log" });
    await settle();
    expect(empty()).toBe("Not read yet");
    core.finish(core.running("ledger.list"), refuse("internal", "It broke."));
    await settle();
    expect([empty(), texts().includes("It broke.")]).toEqual(["Could not be read", true]);
    core.on("ledger.list", () => ({ changes: [] }));
    await show({ atlas: { last_change: "chg_20" } });
    expect([empty(), texts().includes("It broke.")]).toEqual(["No changes yet", false]);
    await press("log-check");
    expect(isOff("log-check")).toBe(true);
    await go("inbox");
    await go("log");
    core.finish(core.running("ledger.check"), { checked: 4, changed_outside: [] });
    await settle();
    expect([says("4 files checked"), isOff("log-check")]).toEqual([false, false]);
  });

  test("Atlas leaves when switching to Mods or focusing a non-Home session, without undoing Mods or breaking Home", async () => {
    // A page stays when Home becomes the session under it
    await start({ atlas_open: true }, { desk: { atlas_open: true } });
    await show({ desk: { session: "ses_9" } });
    expect(page()).toBe("inbox");
    // Mods are not sent away from under it
    await open("memory");
    take();
    setUi({ plugins_open: true });
    await settle();
    expect([take(), asked()]).toEqual([[], false]);
    // a regular session leaves it, and one that is first told of does not
    await open("memory", { desk: undefined });
    await show({ desk: SEEN.desk });
    expect(page()).toBe("memory");
    await goes("session.focus", { session: "ses_2" });
    expect([page(), asked()]).toEqual(["", false]);
  });

  test("an open question about undoing keeps the page until it is answered", async () => {
    await open("log");
    await press("log-since");
    await goes("view.focus", { widget: "atlas:inbox" });
    expect(page()).toBe("log");
    await decide(false);
    expect(page()).toBe("inbox");
  });

  test("navigation invalidates the view, gates offline and disallowed actions, guards late replies, and reflects both log sources", async () => {
    // 1. Back and offline tab switches notify the view and dismiss stale offline focus locally without sending
    const { notified: getNotified } = await import("./atlas_core");
    await start({}, { navigation: { focus: "atlas:inbox" } });
    setUi({ core: { state: "offline" } });
    await settle();
    sent.length = 0;
    const beforeSwitch = (await import("./atlas_core")).notified;
    await go("log");
    expect([page(), (await import("./atlas_core")).notified > beforeSwitch, sent]).toEqual(["log", true, []]);
    expect(isOff("log-tools")).toBe(true);
    const beforeBack = (await import("./atlas_core")).notified;
    await press("atlas-back");
    expect([isClosed(), (await import("./atlas_core")).notified > beforeBack, sent]).toEqual([true, true, []]);

    // 2. Links, Chat, and list reads respect actions.can
    await open("inbox", { actions: { can: ["proposal.dismiss"] } });
    expect([isOff("proposal-link-prop_1"), isOff("atlas-safety")]).toEqual([true, true]);
    sent.length = 0;
    await go("log");
    expect(sent).toEqual([]);
    await go("chat");
    expect(sent).toEqual([]);

    // 3. Delayed model-picker reply doesn't yank user from Log to Chat; older approval doesn't overwrite newer Undo
    await open("inbox");
    core.on("atlas.pick_model", () => LATER);
    await press("atlas-model");
    await go("log");
    core.finish(core.running("atlas.pick_model"), {});
    await settle();
    expect(page()).toBe("log");

    await go("inbox");
    core.on("proposal.approve", () => LATER);
    await press("proposal-read-prop_1");
    await press("proposal-approve-prop_1");
    await press("proposal-read-prop_2");
    await press("proposal-approve-prop_2");
    const [firstApprove, secondApprove] = core.runningAll("proposal.approve");
    put({ atlas: { last_change: "chg_22" } });
    core.finish(secondApprove, { proposal: "prop_2", change: "chg_22" });
    await settle();
    core.finish(firstApprove, { proposal: "prop_1", change: "chg_21" });
    await settle();
    expect(panel.pages.inbox.undo).toBe("chg_22");
    expect(control("inbox-undo")).toBeDefined();

    // 4. Log empty state reflects unread/failed adoptions and unreadable ledger reply
    const empty = () => last(named("ListDetailShell")[0], "empty_list");
    await start();
    core.on("ledger.list", () => ({ changes: [] }));
    core.on("library.adoptions", () => LATER);
    setUi({ atlas_open: true, atlas_tab: "log" });
    await settle();
    expect(empty()).toBe("Not read yet");
    core.finish(core.running("library.adoptions"), refuse("internal", "Adoptions unreadable."));
    await settle();
    expect([empty(), texts().includes("Adoptions unreadable.")]).toEqual(["Could not be read", true]);
    core.on("library.adoptions", () => ({ backups: [] }));
    core.on("ledger.list", () => ({ changes: [], unreadable: "Ledger file torn." }));
    await show({ atlas: { last_change: "chg_30" } });
    expect([empty(), texts().includes("Ledger file torn.")]).toEqual(["Could not be read", true]);
  });
});
