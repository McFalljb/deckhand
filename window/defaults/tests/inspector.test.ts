// The inspector. (What draws them: inspector.ts.)
import { beforeEach, describe, expect, test } from "bun:test";
import { readdirSync } from "node:fs";
import { lint } from "../../../scripts/check-ui-kit.mjs";
import { all, last, ROOT } from "./load";
import { AGENT, answer, API, begin, change, control, cx, draw, ids, Inspector, listeners, named, open, panel, PANELS, press, ran, read, REPO, rig, said, sends, SESSION, settle, TABS, told, views, write } from "./inspector";
beforeEach(begin);

describe("the panels' files", () => {
  const layout = JSON.parse(read(`${ROOT}layouts/main.json`));

  test("each manifest names its slot, which the layout has and draws", () => {
    for (const name of PANELS) {
      expect(JSON.parse(read(`${ROOT}panels/${name}/panel.json`))).toEqual({ slot: name, order: 0, ...(name === "inspector" ? { not_yet: true } : {}) });
      expect(layout.slots).toContain(name);
      expect(JSON.stringify(layout.root)).toContain(`{"slot":"${name}"`);
    }
  });

  for (const name of PANELS) {
    for (const file of readdirSync(`${ROOT}panels/${name}`).filter((one) => one.endsWith(".js"))) {
      test(`${name}/${file} keeps to the kit, with no exception`, () => {
        const source = read(`${ROOT}panels/${name}/${file}`);
        expect(lint(source, file)).toEqual([]);
        expect(source).not.toContain("kit-lint-allow");
      });
    }
  }

  test("every command they name is declared", () => {
    const sources = PANELS.flatMap((name) => readdirSync(`${ROOT}panels/${name}`).filter((one) => one.endsWith(".js")).map((file) => read(`${ROOT}panels/${name}/${file}`))).join("\n");
    const types = new Set([...sources.matchAll(/type: "([\w.]+)"|does\("([\w.]+)"/g)].map((found) => found[1] ?? found[2]));
    expect(types.size).toBeGreaterThan(3);
    const declared = API + read(`${REPO}schema/v2/protocol.gen.ts`);
    expect([...types].filter((type) => !declared.includes(`"${type}": {`))).toEqual([]);
    const actions = [...sources.matchAll(/\brun\("(\w+)"\)/g)].map(([, id]) => id);
    expect([...actions, "settings", "atlas_tab_chat"].filter((id) => !API.includes(`| "${id}"`))).toEqual([]);
  });
});

describe("the inspector", () => {
  test("has a way to shut it", async () => {
    open(Inspector);
    expect(await ran("inspector-close")).toEqual(["toggle_right"]);
  });

  test("takes a file that is dropped on it for nothing, so the window does not open it", () => {
    open(Inspector);
    const { drawn } = panel.render(cx);
    expect(drawn.component).toBe("div");
    expect(last(drawn, "on_drop")({ paths: ["/tmp/a.txt"] }, cx)).toBeUndefined();
  });

  test("draws before the first view, and drawing does nothing but draw", () => {
    for (const slice of Object.keys(views)) views[slice] = {};
    open(Inspector);
    expect(named("EmptyState").map((one) => one.args[0])).toEqual(["No session on screen"]);
    expect([told, listeners]).toEqual([[], []]); // a listener on the store would outlive the panel
  });

  test("what it has no use for does not draw it again", () => {
    open(Inspector);
    expect(change({ usage: { items: [1] }, files: { entries: [{ path: "a" }] }, settings: { theme: "x" }, notifications: { unread: 2 } })).toBe(false);
    // a view that comes again with the same rows, and what the session's own row says of it
    expect(change({ sessions: { open: views.sessions.open.map((row: any) => ({ ...row, working: true, title: "Other" })) }, tabs: { items: [...TABS] }, desk: { left_width: 9 } })).toBe(false);
    expect(change({ agents: { items: [{ ...AGENT, state: "error" }] } })).toBe(true);
    expect(change({ agents: { items: [...views.agents.items, { session: 8, tab: 80 }] } })).toBe(false); // another session's
  });
});

describe("the session on screen", () => {
  test("of a machine that is offline nothing is shown as if it ran", () => {
    const panels = [{ id: "todos", rows: [{ id: "1", text: "Write" }] }];
    const machines = (status: string) => open(Inspector, { workspaces: { machines: [{ no: 1, name: "Studio", status }] }, sessions: { open: [{ ...SESSION, machine: 1 }] }, agents: { items: [{ ...AGENT, panels }] } });
    machines("connected");
    expect(said()).toContain("Write");
    machines("offline");
    expect(said()).not.toContain("Write");
    expect(said().some((text) => text.startsWith("Studio is offline."))).toBe(true);
  });

  test("continues on another machine, where that can take it", async () => {
    const to = { label: "Studio", project_id: "p1", pi_session_id: "s", to_project_id: "p9", run: true, folder: "/w" };
    open(Inspector, { sessions: { open: [{ ...SESSION, handoff: [to, { label: "Old: offline" }] }] } });
    const { label, ...rest } = to;
    expect(await sends("handoff-0")).toEqual({ type: "pi_handoff", ...rest });
    expect(last(control("handoff-1"), "disabled")).toBe(true);
  });

  const item = (more: any) => ({ id: "q", rev: 2, title: "Which one?", mode: "single", status: "open", options: [{ label: "A" }, { label: "B" }], ...more });
  const asked = (more: any) => open(Inspector, { agents: { items: [{ ...AGENT, action_items: [item(more)] }] } });
  const answered = { type: "action_item_answer", tab_id: 70, item_id: "q", rev: 2 };

  test("an action item takes a choice, several, or words", async () => {
    asked({});
    expect(await sends("answer-70-q-2-1")).toEqual({ ...answered, selected: [1] });
    expect(await sends("item-tab-70-q-2")).toEqual({ type: "focus_tab", tab_id: 70 });

    asked({ mode: "multi" });
    expect(last(control("answer-70-q-2"), "disabled")).toBe(true);
    for (const i of [1, 0]) last(control(`choose-70-q-2-${i}`), "on_change")(true, cx);
    expect(await sends("answer-70-q-2")).toEqual({ ...answered, selected: [0, 1] });

    asked({ mode: "open", options: [] });
    expect(await write("write-item-70-q-2", " neither ")).toMatchObject({ ...answered, text: "neither" });
  });

  const waits = (mode: string, given: any, more: any = {}) => {
    asked({ mode, status: "answered_pending", free_text: true, ...more });
    change({ queued_answers: { "70:q:2": given } });
  };

  test("a note on a queued answer goes with what was chosen before", async () => {
    waits("multi", { selected: [0, 1], text: "" });
    expect([0, 1].map((i) => last(control(`choose-70-q-2-${i}`), "checked"))).toEqual([true, true]);
    expect(await write("write-item-70-q-2", "in that order")).toEqual({ ...answered, selected: [0, 1], text: "in that order" });
    waits("single", { selected: [1], text: "" });
    expect([0, 1].map((i) => last(control(`answer-70-q-2-${i}`), "selected"))).toEqual([false, true]);
    expect(await write("write-item-70-q-2", "for now")).toEqual({ ...answered, selected: [1], text: "for now" });
  });

  test("a choice on a queued answer goes with the note written before", async () => {
    waits("multi", { selected: [0], text: "later" });
    expect(said()).toContain("later");
    last(control("choose-70-q-2-1"), "on_change")(true, cx);
    expect(await sends("answer-70-q-2")).toEqual({ ...answered, selected: [0, 1], text: "later" });
    // what was drafted is done with: now the core says what waits
    change({ queued_answers: { "70:q:2": { selected: [1], text: "sooner" } } });
    expect([0, 1].map((i) => last(control(`choose-70-q-2-${i}`), "checked"))).toEqual([false, true]);
    waits("single", { selected: [0], text: "later" });
    expect(await sends("answer-70-q-2-1")).toEqual({ ...answered, selected: [1], text: "later" });
  });

  test("the field begins with the queued words, and keeps those of a draft", async () => {
    waits("open", { selected: [], text: "Use B" }, { options: [] });
    await press("write-item-70-q-2");
    expect(panel.field.value()).toBe("Use B");
    panel.field.set_value("Use B, please");
    await press("cancel-item-70-q-2");
    await press("write-item-70-q-2");
    expect(panel.field.value()).toBe("Use B, please");
    await press("send-item-70-q-2");
    change({ queued_answers: { "70:q:2": { selected: [], text: "Use B, please" } } });
    await press("write-item-70-q-2");
    expect(panel.field.value()).toBe("Use B, please");
    panel.field.set_value(" ");
    expect(await press("send-item-70-q-2")).toEqual([]); // nothing to say
  });

  test("a single choice and a note are one answer", async () => {
    asked({ free_text: true });
    await press("write-item-70-q-2");
    panel.field.set_value("but slowly");
    expect(await press("answer-70-q-2-0")).toEqual([]); // chosen, and sent with the note
    expect(await press("answer-70-q-2-1")).toEqual([]);
    expect([0, 1].map((i) => last(control(`answer-70-q-2-${i}`), "selected"))).toEqual([false, true]);
    expect(await sends("send-item-70-q-2")).toEqual({ ...answered, selected: [1], text: "but slowly" });
    // and the note can be taken back
    waits("single", { selected: [1], text: "but slowly" });
    expect(await write("write-item-70-q-2", "")).toEqual({ ...answered, selected: [1] });
  });

  test("a refused answer stays as it was drafted; one hidden in part is not changed here", async () => {
    waits("multi", { selected: [0], text: "" });
    last(control("choose-70-q-2-1"), "on_change")(true, cx);
    rig.answer = { ok: false, error: "The agent changed this question" };
    await write("write-item-70-q-2", "both");
    expect(panel.field.value()).toBe("both");
    expect(last(control("choose-70-q-2-1"), "checked")).toBe(true);
    waits("multi", { selected: [0], text: "See PLAN.md", redacted: true });
    expect(["choose-70-q-2-0", "answer-70-q-2"].map((id) => last(control(id), "disabled"))).toEqual([true, true]);
    expect(ids()).not.toContain("write-item-70-q-2");
  });

  test("todos: the open ones, the others on request; a row's own actions", async () => {
    const rows = [{ head: true, text: "Todos" }, { id: "1", text: "Write", actions: [{ id: "done", label: "Mark done" }, { id: "dismiss", label: "Dismiss" }] }, { id: "2", text: "Read", badge: "done", tone: "success" }];
    open(Inspector, { desk: { allowed: { "panel.action": true } }, agents: { items: [{ ...AGENT, panels: [{ id: "todos", rows }] }] } });
    expect(said()).toContain("1/2");
    expect(named("div").map((one) => last(one, "w"))).toContain("50%"); // the bar
    expect(said()).not.toContain("Read");
    await press("all-panel-70-todos");
    expect(said()).toContain("Read");
    last(named("Row").find((one) => last(one, "label") === "Write")!, "on_click")({}, cx);
    const act = { type: "panel.action", tab_id: 70, panel: "todos", row: "1" };
    expect(await sends("row-70:todos:1:1-done")).toEqual({ ...act, action: "done" });
    expect(await sends("row-70:todos:1:1-dismiss")).toEqual({ ...act, action: "dismiss" });
    // what the core refuses from here is not offered
    change({ desk: { allowed: { "panel.action": false } } });
    expect(last(control("row-70:todos:1:1-done"), "disabled")).toBe(true);
  });

  /** Presses the row that is called `label`. */
  const pick = (label: string) => last(draw().findLast((one) => one.component === "Row" && last(one, "label") === label)!, "on_click")({}, cx);
  const modal = () => named("FormModal").find((one) => one.calls.some((call) => call.name === "submit_label" && ["Done", "Send"].includes(call.args[0])))!;

  test("the panels are those of the agent in front; of all of them, beside a shell", () => {
    const agent = (tab: number, text: string) => ({ ...AGENT, tab, panels: [{ id: "todos", rows: [{ id: "1", text }] }] });
    open(Inspector, { agents: { items: [agent(70, "Mine"), agent(71, "Other's")] } });
    expect([said().includes("Mine"), said().includes("Other's")]).toEqual([true, false]);
    change({ desk: { active_tab: 71 } });
    expect([said().includes("Mine"), said().includes("Other's")]).toEqual([false, true]);
    change({ desk: { active_tab: 72 }, tabs: { items: [...TABS, { id: 72, session: 7, kind: "shell", title: "zsh" }] } });
    expect([said().includes("Mine"), said().includes("Other's")]).toEqual([true, true]);
  });

  const stop = { id: "stop-run", label: "Stop run" };
  const RUN = { id: "a", title: "Scout", text: "Scout · 2m14s", badge: "running", chips: ["sonnet-5", "high", "3 steps", "18 tools", "168k/200k"].map((label) => ({ label })), subtitle: "Reads", task: "Read it all", output: "line 1", cost: "$0.42", actions: [stop] };
  const STEP = { id: "a1", title: "Reader", badge: "done", indent: 1, actions: [stop, { id: "open", label: "Open" }] };
  const crew = (rows: any[], more: any = {}) => open(Inspector, { agents: { items: [{ ...AGENT, harness: "pi", panels: [{ id: "subagents", rows }] }] }, desk: { allowed: { "panel.action": true } }, ...more });

  test("the crew: a run with its steps, its time, its context, and how many there are", async () => {
    crew([RUN, STEP, { id: "b", title: "Critic", badge: "waiting", chips: [{ label: "opus-5" }, { label: "196k/200k" }] }]);
    expect(said()).toEqual(expect.arrayContaining(["Crew", "1 working · 1 waiting", "Scout", "2m14s", "sonnet-5 · high thinking · 3 steps · 18 tools · $0.42", "168k / 200k", "Reader"]));
    const ink = (text: string) => last(named("Text").find((one) => one.args[0] === text)!, "ink");
    expect([ink("168k / 200k"), ink("196k / 200k")]).toEqual(["warning", "danger"]);
    expect(named("div").map((one) => last(one, "w")).filter((width) => /%$/.test(width))).toEqual(["84%", "98%"]);
    expect(ids().filter((id) => id.startsWith("all-"))).toEqual([]);
    expect(said()).not.toContain("Reads"); // the start of its prompt: its details have it
    // by its label, which a narrow card would cut off after its kind
    crew([{ id: "w", title: "deckhand.worker · Fix the list", badge: "running", chips: [{ label: "opus-5" }] }, { id: "g", title: "workflow · 2 agents", badge: "running" }, { ...STEP, title: "worker" }]);
    expect(said()).toEqual(expect.arrayContaining(["Fix the list", "worker · opus-5", "workflow · 2 agents", "worker"]));
    // Claude Code's few words for one
    open(Inspector, { agents: { items: [{ ...AGENT, harness: "claude", panels: [{ id: "crew", rows: [{ id: "c", title: "Explore", subtitle: "Find the parser", badge: "Running", context_tokens: 52_000 }] }] }] } });
    expect(said()).toEqual(expect.arrayContaining(["Explore", "Find the parser", "52k tokens"]));

    crew([1, 2, 3, 4, 5].map((n) => ({ id: `r${n}`, title: `Run ${n}`, badge: n > 3 ? "done" : "running" })));
    expect(said()).not.toContain("Run 4");
    expect(last(control("all-panel-70-subagents"), "label")).toBe("View all 5 · 2 done");
    await press("all-panel-70-subagents");
    expect(said()).toContain("Run 5");
  });

  test("a worker opens its details; the action of the whole run is on the run alone", async () => {
    crew([RUN, STEP]);
    pick("Details for Scout");
    expect(modal().args[1]).toBe("Scout");
    expect(said()).toEqual(expect.arrayContaining(["Task", "Read it all", "Latest output", "line 1", "168k of 200k tokens · 84%", "Steps"]));
    expect(ids()).toContain("detail-70:subagents:0:a-stop-run");
    pick("Details for Reader"); // its step, in the dialog
    expect(modal().args[1]).toBe("Reader");
    expect(ids().filter((id) => id.startsWith("detail-"))).toEqual(["detail-70:subagents:1:a1-open"]);
    expect(await sends("detail-70:subagents:1:a1-open")).toEqual({ type: "panel.action", tab_id: 70, panel: "subagents", row: "a1", action: "open" });
    expect(panel.details.is_open()).toBe(false);
    // it went while it was looked at
    pick("Details for Scout");
    change({ agents: { items: [{ ...AGENT, panels: [] }] } });
    expect(modal().args[1]).toBe("No longer listed");
    // and nothing is stopped from where that is refused
    crew([RUN], { desk: { allowed: {} } });
    pick("Details for Scout");
    expect(last(control("detail-70:subagents:0:a-stop-run"), "disabled")).toBe(true);
  });

  test("background shells: pi's two rows are one, and Claude Code's marks are read", () => {
    const rows = [{ id: "sh1", text: "sh1 45s · watching ready|error", tone: "accent" }, { id: "sh1", text: "npm run dev" }, { text: "● bash · cargo build" }, { text: "✓ bash · ls" }];
    open(Inspector, { agents: { items: [{ ...AGENT, panels: [{ id: "background", title: "Background shells", rows }] }] } });
    expect(said()).toEqual(expect.arrayContaining(["npm run dev", "Running · 45s · watching ready|error", "cargo build", "Running", "ls", "Done"]));
    const inks = named("Icon").filter((one) => one.args[0] === "terminal").map((one) => last(one, "ink"));
    expect(inks).toEqual(["info", "info", "success"]);
    pick("Details for npm run dev");
    expect(modal().args[1]).toBe("Background shell");
    expect(Object.fromEntries(named("KeyValueRow").map((one) => one.args))).toMatchObject({ Status: "Running", "Running for": "45s", Output: "Watching ready|error", Shell: "sh1" });
  });

  const form = () => named("FormModal").find((one) => one.calls.some((call) => call.name === "submit_label" && /Submit|answer/.test(call.args[0])))!;

  test("Answer… shows all of a question, and sends nothing before Submit", async () => {
    asked({ free_text: true, context: "Both pass.", fallback: " ", default_plan: "I keep A." });
    expect(await press("open-70-q-2")).toEqual([]);
    expect(form().args[1]).toBe("Which one?");
    expect(said()).toEqual(expect.arrayContaining(["Both pass.", "If you don't answer", "I keep A.", "Sends when idle", "1", "2"]));
    expect(last(form(), "submit_disabled")).toBe(true);
    pick("1. A");
    pick("2. B"); // one choice: the last
    expect([told, last(form(), "submit_disabled")]).toEqual([[], false]);
    panel.answer.text.set_value("but slowly");
    last(form(), "on_submit")(cx);
    await settle();
    expect(told.filter(({ what }) => what === "command").map(({ args }) => args[0])).toEqual([{ ...answered, selected: [1], text: "but slowly" }]);
    expect([panel.answer.overlay.is_open(), panel.answer.text.value()]).toEqual([false, ""]);
  });

  test("the palette's way to it opens the first that waits, and says when there is none", async () => {
    asked({ free_text: true });
    change({ ui: { answer_open: true } });
    draw();
    await settle();
    expect([panel.answer.overlay.is_open(), form().args[1], views.ui.answer_open]).toEqual([true, "Which one?", null]);
    change({ agents: { items: [AGENT] }, ui: { answer_open: true } });
    draw();
    await settle();
    expect(told.filter(({ what }) => what === "toast").map(({ args }) => args[0])).toEqual(["No question is open here"]);
  });

  test("an answer's words are as long as the core takes them, in bytes", async () => {
    asked({ mode: "open", options: [] });
    change({ agents: { items: [{ ...AGENT, state: "working", action_items: [item({ mode: "open", options: [] })] }] } });
    await press("open-70-q-2");
    expect(said()).toContain("Queues for the next turn");
    for (const [text, refused] of [["é".repeat(2048), false], ["é".repeat(2048) + "a", true], ["  ", true]] as const) {
      panel.answer.text.set_value(text);
      expect(last(form(), "submit_disabled")).toBe(refused);
    }
    // the agent took it back meanwhile
    change({ agents: { items: [AGENT] } });
    expect(form().args[1]).toBe("This question is gone");
  });

  test("a document: its name and state, how many are open, and the project's tools", async () => {
    const page = { id: 90, session: 7, kind: "markdown", set: "ide", title: "README.md", dirty: true };
    open(Inspector, {
      desk: { active_tab: 90 },
      tabs: { items: [...TABS, page, { id: 91, session: 7, kind: "editor", set: "ide", title: "a.js" }] },
      agents: { items: [{ ...AGENT, panels: [{ id: "todos", rows: [{ id: "1", text: "Mine" }] }] }] },
    });
    change({ tools: { catalog: { items: [{ id: "t", name: "Search", here: { on: true } }, { id: "u", name: "Off", here: { on: false } }] } } });
    expect(said()).toEqual(expect.arrayContaining(["README.md", "Modified", "2 open · 1 unsaved", "Project tools", "Search"]));
    expect(said()).not.toContain("Off");
    expect(said()).not.toContain("Mine"); // an agent's workers are not a file's
    change({ tabs: { items: [...views.tabs.items, { id: 92, session: 7, kind: "changes", set: "ide", title: "Changes" }] }, desk: { active_tab: 92 } });
    expect(said()).toContain("Mine"); // but its changes are looked at while it works
    change({ desk: { active_tab: 90 } });
    expect(await ran("tools-manage")).toEqual(["show_tools"]);
  });

  test("the panes of mods that go beside the work are under it", () => {
    const panes = [{ id: "main", title: "Clock", kind: "gpui" }, { id: "page", kind: "gpui", placement: "tab" }, { id: "old", kind: "lua" }];
    open(Inspector, { mods: { items: [{ id: "clock", contributes: { panes } }, { id: "quiet" }] } });
    expect(named("ModSlot").map((one) => one.args)).toEqual([["mod-clock-main", { mod: "clock", pane: "main" }]]);
  });
});

test("no two of its controls share an id", () => {
  const items = [{ ...AGENT, panels: [{ id: "todos", rows: [{ id: "1", text: "a" }, { id: "1", text: "b", badge: "x" }] }], action_items: [{ id: "q", rev: 1, title: "?", mode: "multi", status: "open", options: [{ label: "A" }] }] }];
  open(Inspector, { agents: { items } });
  const drawn = ids();
  expect(drawn.filter((id, i) => drawn.indexOf(id) !== i)).toEqual([]);
});
