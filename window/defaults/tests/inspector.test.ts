// The inspector, on the new core. (What draws it: inspector_core.ts.)
import { describe, expect, test } from "bun:test";
import { readdirSync, readFileSync } from "node:fs";
import { lint } from "../../../scripts/check-ui-kit.mjs";
import { last, ROOT } from "./load";
import {
  agent, CAN, control, copied, core, cx, does, draw, ids, isOff, LATER, machine, model, named, pick, press, project, ran, redrawn, refuse, said, SEEN, sent, session, settle, setUi, show, start, store, tab, tick, timers, toasts, tools,
  view, workspaces, write,
} from "./inspector_core";

const read = (path: string) => readFileSync(`${ROOT}${path}`, "utf8");
/** Before the core has said anything. */
const NOTHING = Object.fromEntries(Object.keys(SEEN).map((name) => [name, undefined]));

describe("the panels' files", () => {
  const PANELS = ["inspector", "update_bar", "status_bar"];
  const scripts = (name: string) => readdirSync(`${ROOT}panels/${name}`).filter((one) => one.endsWith(".js"));
  const layout = JSON.parse(read("layouts/main.json"));

  test("each manifest names its slot, which the layout has and draws", () => {
    for (const name of PANELS) {
      expect(JSON.parse(read(`panels/${name}/panel.json`))).toEqual({ slot: name, order: 0 });
      expect(layout.slots).toContain(name);
      expect(JSON.stringify(layout.root)).toContain(`{"slot":"${name}"`);
    }
  });

  test("each keeps to the kit, with no exception", () => {
    for (const name of PANELS)
      for (const file of scripts(name)) {
        const source = read(`panels/${name}/${file}`);
        expect([file, lint(source, file), source.includes("kit-lint-allow")]).toEqual([file, [], false]);
      }
  });

  test("every command they name is declared", () => {
    const sources = PANELS.flatMap((name) => scripts(name).map((file) => read(`panels/${name}/${file}`))).join("\n");
    const api = read("types/deckhand.d.ts");
    const declared = api + read("../../schema/v2/protocol.gen.ts");
    const types = new Set([...sources.matchAll(/type: "([\w.]+)"|does\("([\w.]+)"/g)].map((found) => found[1] ?? found[2]));
    expect(types.size).toBeGreaterThan(5);
    expect([...types].filter((type) => !declared.includes(`"${type}": {`))).toEqual([]);
    const actions = [...sources.matchAll(/\brun\("(\w+)"\)/g)].map(([, id]) => id);
    expect([...actions, "settings", "atlas_tab_chat"].filter((id) => !api.includes(`| "${id}"`))).toEqual([]);
  });
});

describe("the inspector", () => {
  test("has a way to shut it", async () => {
    await start();
    expect([await press("inspector-close"), ran]).toEqual([[], ["toggle_right"]]);
  });

  test("takes a file that is dropped on it for nothing, so the window does not open it", async () => {
    await start();
    const { drawn } = view.render(cx);
    expect(drawn.component).toBe("div");
    expect(last(drawn, "on_drop")({ paths: ["/tmp/a.txt"] }, cx)).toBeUndefined();
  });

  test("draws before the first view, and drawing does nothing but draw", async () => {
    await start(NOTHING);
    expect([said().includes("Not read yet"), named("EmptyState"), ids()]).toEqual([true, [], ["inspector-close"]]);
    expect([sent, ran, toasts, timers]).toEqual([[], [], [], []]);
    // a session without its tabs isn't one with nothing in it, either
    await show({ desk: SEEN.desk, sessions: SEEN.sessions });
    expect(said()).toContain("Not read yet");
    // Atlas open without its view yet, or with its session while sessions/tabs are unread, is still unread
    await start({ desk: { ...SEEN.desk, atlas_open: true }, atlas: undefined });
    expect(said()).toContain("Not read yet");
    await start({ desk: { atlas_open: true, left_tab: "sessions" }, atlas: { name: "Atlas", open: true, mark: "quiet", unread: 0, proposals: [], memory_indexing: false, session: "ses_9" }, sessions: undefined, tabs: undefined });
    expect([said().includes("Not read yet"), named("EmptyState")]).toEqual([true, []]);
    await show({ sessions: {}, tabs: {}, desk: { atlas_open: false, left_tab: "sessions" } });
    expect(named("EmptyState").map((one) => one.args[0])).toEqual(["No session on screen"]);
    await press("session-new");
    expect(ran).toEqual(["new_session"]);
  });

  test("empty isn't unknown: what was not read is named, and nothing says that there is none", async () => {
    const quiet = "No activity yet. Tasks, subagents and questions will appear here.";
    await start();
    expect(said()).toContain(quiet);
    await start({ agents: undefined, plugins: undefined, workspaces: undefined });
    expect(said().filter((text) => text.endsWith("Not read yet"))).toEqual(["Subagents and background shells: Not read yet", "Panes of plugins: Not read yet", "Machines and Dry Docks: Not read yet"]);
    expect(said()).not.toContain(quiet);
    // nor can anything be sent before the core said what may be
    await start({ ...asked({}), actions: undefined });
    expect(["answer-agt_1-q-2-0", "open-agt_1-q-2", "item-tab-agt_1-q-2"].map(isOff)).toEqual([true, true, true]);
  });

  test("what it has no use for does not draw it again", async () => {
    await start({ agents: { ...agent("agt_1"), ...agent("agt_9") }, sessions: { ...SEEN.sessions, ...session("ses_2", ["tab_9"]) } });
    await show({ agents: { ...agent("agt_1"), ...agent("agt_9", { activity: { state: "working" } }) } }); // another session's
    await show({ sessions: { ...session("ses_1", ["tab_1"], { title: "Other", unseen: true }), ...session("ses_2", ["tab_9"]) }, desk: { ...SEEN.desk, left_tab: "jobs" } });
    await show({ navigation: { left_open: true, right_open: true, left_width: 280, right_width: 320, drawer_width: 400, drawer_pinned: false, sidebar: "projects", folded: [], sort: {} } });
    expect(redrawn).toBe(0);
    await show({ agents: agent("agt_1", { activity: { state: "working" } }) });
    expect(redrawn).toBeGreaterThan(0);
  });
});

const FAR = "00000000000000b2";
const todos = (...all: string[]) => all.map((text) => ({ text, state: "pending" }));
const holds = (more: object, id = "tab_1", of = "agt_1") => tab(id, { kind: "agent", agent: of, ...more });

const item = ({ asked = {}, ...more }: any = {}) => ({ asked: { item: "q", question: "Which one?", options: [{ label: "A" }, { label: "B" }], ...asked }, rev: 2, state: { state: "open" }, free_text: false, ...more });
/** What is seen when an agent asks. */
const asked = (more: object, shows: object = {}) => ({ tabs: holds({ action_items: [item(more)], ...shows }) });
const waits = (chosen: string[], text: string | undefined, more: any = {}) => asked({ free_text: true, ...more, state: { state: "answered", rev: 1, chosen, ...(text !== undefined && { text }), ...more.state } });
const answered = { type: "action_item.answer", agent: "agt_1", item: "q", rev: 2 };
const Q = "agt_1-q-2";
const checked = (kind: string, how: string) => [0, 1].map((i) => last(control(`${kind}-${Q}-${i}`), how));

describe("the session on screen", () => {
  test("of a machine that is offline nothing is shown as if it ran", async () => {
    const at = (id: string) => `${id}@${FAR}`;
    const far = { desk: { ...SEEN.desk, session: at("ses_1"), tab: at("tab_1") }, sessions: { [at("ses_1")]: { ...session("ses_1", [at("tab_1")]).ses_1, session: at("ses_1") } }, tabs: { [at("tab_1")]: { ...holds({ todos: todos("Write") }, "tab_1", at("agt_1")).tab_1, tab: at("tab_1"), session: at("ses_1") } }, agents: { [at("agt_1")]: agent(at("agt_1"))[at("agt_1")] } };
    await start({ ...far, workspaces: workspaces({ machines: [machine(FAR)] }) });
    expect(said()).toContain("Write");
    await show({ workspaces: workspaces({ machines: [machine(FAR, { state: "offline" })] }) });
    expect(said()).not.toContain("Write");
    expect(said()).toContain("Studio is offline. Reconnect in Machines to see live activity.");
  });

  test("continues on another machine, where that can take it", async () => {
    const [there, second] = [`prj_9@${FAR}`, `prj_8@${FAR}`];
    const can = { sessions: session("ses_1", ["tab_1"], { conversation: "conv_a" }), agents: agent("agt_1", { harness: "pi", conversation: "conv_a" }), workspaces: workspaces({ machines: [machine(FAR, { core: "run-4" })] }) };
    await start({ ...can, projects: { ...project("prj_1", { elsewhere: [there] }), ...project(there, { folder: "/srv/app" }) } });
    expect(last(control("handoff-0"), "label")).toBe("Studio in App");
    core.on("conversation.resume_copy", () => ({ session: "ses_5" }));
    expect(await press("handoff-0")).toEqual([{ type: "conversation.resume_copy", conversation: "conv_a", to: FAR, project: there, core: "run-4", folder: "/srv/app" }]);
    // two there: each by its folder. One that went offline meanwhile takes none
    await show({ projects: { ...project("prj_1", { elsewhere: [there, second] }), ...project(there, { folder: "/srv/app" }), ...project(second, { folder: "/tmp/app" }) }, workspaces: workspaces({ machines: [machine(FAR, { state: "offline" })] }) });
    expect([0, 1].map((i) => [last(control(`handoff-${i}`), "label"), isOff(`handoff-${i}`)])).toEqual([["Studio in App (/srv/app)", true], ["Studio in App (/tmp/app)", true]]);
    await show({ agents: agent("agt_1", { conversation: "conv_a" }) }); // only pi's can
    expect(ids()).not.toContain("handoff-0");
  });

  test("an action item takes a choice, several, or words", async () => {
    await start(asked({}));
    expect(await press(`answer-${Q}-1`)).toEqual([{ ...answered, chosen: [1] }]);
    expect(await press(`item-tab-${Q}`)).toEqual([{ type: "tab.focus", tab: "tab_1" }]);
    expect(ids()).not.toContain(`write-item-${Q}`); // only its options

    await start(asked({ asked: { several: true } }));
    expect(isOff(`answer-${Q}`)).toBe(true);
    for (const i of [1, 0]) await tick(`choose-${Q}-${i}`, true);
    expect(await press(`answer-${Q}`)).toEqual([{ ...answered, chosen: [0, 1] }]);

    await start(asked({ asked: { options: undefined } }));
    expect(await write(`write-item-${Q}`, " neither ")).toEqual([{ ...answered, text: "neither" }]);
  });

  test("a note on a queued answer goes with what was chosen before", async () => {
    await start(waits(["A", "B"], undefined, { asked: { several: true } }));
    expect(checked("choose", "checked")).toEqual([true, true]);
    expect(await write(`write-item-${Q}`, "in that order")).toEqual([{ ...answered, chosen: [0, 1], text: "in that order" }]);
    await start(waits(["B"], undefined));
    expect(checked("answer", "selected")).toEqual([false, true]);
    expect(await write(`write-item-${Q}`, "for now")).toEqual([{ ...answered, chosen: [1], text: "for now" }]);
    // the core says what was chosen by its words, and two can say the same
    expect(model.answerOf(item({ asked: { options: [{ label: "A" }, { label: "A" }, { label: "B" }] }, state: { state: "answered", rev: 1, chosen: ["A", "B", "A"] } }))).toEqual({ chosen: new Set([0, 2, 1]), text: "", whole: true });
  });

  test("a choice on a queued answer goes with the note written before", async () => {
    await start(waits(["A"], "later", { asked: { several: true } }));
    expect(said()).toContain("later");
    await tick(`choose-${Q}-1`, true);
    expect(await press(`answer-${Q}`)).toEqual([{ ...answered, chosen: [0, 1], text: "later" }]);
    // what was drafted is done with: now the core says what waits
    await show(waits(["B"], "sooner", { asked: { several: true } }));
    expect(checked("choose", "checked")).toEqual([false, true]);
    await start(waits(["A"], "later"));
    expect(await press(`answer-${Q}-1`)).toEqual([{ ...answered, chosen: [1], text: "later" }]);
  });

  test("the field begins with the queued words, and keeps those of a draft", async () => {
    const open = { asked: { options: undefined } };
    await start(waits([], "Use B", open));
    await press(`write-item-${Q}`);
    expect(view.field.value()).toBe("Use B");
    view.field.set_value("Use B, please");
    await press(`cancel-item-${Q}`);
    await press(`write-item-${Q}`);
    expect(view.field.value()).toBe("Use B, please");
    await press(`send-item-${Q}`);
    await show(waits([], "Use B, please", open));
    await press(`write-item-${Q}`);
    expect(view.field.value()).toBe("Use B, please");
    view.field.set_value(" ");
    expect(await press(`send-item-${Q}`)).toEqual([]); // nothing to say
  });

  test("a single choice and a note are one answer", async () => {
    await start(asked({ free_text: true }));
    await press(`write-item-${Q}`);
    view.field.set_value("but slowly");
    expect([await press(`answer-${Q}-0`), await press(`answer-${Q}-1`)]).toEqual([[], []]); // chosen, and sent with the note
    expect(checked("answer", "selected")).toEqual([false, true]);
    expect(await press(`send-item-${Q}`)).toEqual([{ ...answered, chosen: [1], text: "but slowly" }]);
    // and the note can be taken back
    await start(waits(["B"], "but slowly"));
    expect(await write(`write-item-${Q}`, "")).toEqual([{ ...answered, chosen: [1] }]);
    // a note that was put away isn't in sight, so it doesn't go with a choice, and it isn't lost
    await start(asked({ free_text: true }));
    await press(`write-item-${Q}`);
    view.field.set_value("not yet");
    await press(`cancel-item-${Q}`);
    expect(await press(`answer-${Q}-0`)).toEqual([{ ...answered, chosen: [0] }]);
    await press(`write-item-${Q}`);
    expect(view.field.value()).toBe("not yet");
  });

  test("a refused answer stays as it was drafted; one hidden in part is not changed here", async () => {
    const several = { asked: { several: true } };
    for (const [does, why] of [[() => refuse("stale", "It was asked anew."), "It was asked anew."], [() => refuse("declined", "No."), undefined]] as const) {
      await start(waits(["A"], undefined, several));
      core.on("action_item.answer", does);
      await tick(`choose-${Q}-1`, true);
      await write(`write-item-${Q}`, "both");
      expect([view.field.value(), checked("choose", "checked"), toasts]).toEqual(["both", [true, true], why ? [why] : []]);
    }
    for (const more of [{ state: { shortened: true } }, { asked: { several: true, options: [{ label: "Z" }, { label: "B" }] } }]) {
      await start(waits(["A"], "See PLAN.md", { ...several, ...more }));
      expect([`choose-${Q}-0`, `answer-${Q}`, `open-${Q}`].map(isOff)).toEqual([true, true, true]);
      expect(ids()).not.toContain(`write-item-${Q}`);
    }
  });

  test("without a link nothing can be pressed, and what was written is still there after it", async () => {
    await start(asked({ free_text: true, asked: { several: true } }));
    await tick(`choose-${Q}-1`, true);
    await press(`write-item-${Q}`);
    view.field.set_value("half a tho");
    setUi({ core: { state: "offline", detail: "" } });
    const own = ["inspector-close", "fold-questions", `cancel-item-${Q}`];
    expect(ids().filter((id) => !isOff(id))).toEqual(own);
    view.field.fire("submit"); // (Enter is no button)
    await show({});
    expect([sent, toasts, view.field.value(), checked("choose", "checked")]).toEqual([[], ["Deckhand is not connected, so nothing was done."], "half a tho", [false, true]]);
    // the dialog keeps it, too
    setUi({ core: { state: "connected" } });
    await press(`open-${Q}`);
    setUi({ core: { state: "reconnecting" } });
    expect([last(form(), "submit_disabled"), view.answer.text.value()]).toEqual([true, "half a tho"]);
    setUi({ core: { state: "connected" } });
    await does(last(form(), "on_submit"));
    expect(sent).toEqual([{ ...answered, chosen: [1], text: "half a tho" }]);
  });

  test("a late answer ends only what was sent: another draft, and another question, stay", async () => {
    const two = [item({ free_text: true }), item({ asked: { item: "r", question: "And then?" }, free_text: true })];
    const R = "agt_1-r-2";
    await start({ tabs: holds({ action_items: two }) });
    core.on("action_item.answer", () => LATER);
    await write(`write-item-${Q}`, "first");
    expect([isOff(`answer-${Q}-0`), isOff(`open-${Q}`), isOff(`answer-${R}-0`)]).toEqual([true, true, false]);
    expect(await write(`write-item-${R}`, "")).toEqual([]);
    view.field.set_value("second, unfin");
    core.finish(core.running("action_item.answer"), {});
    await show({ tabs: holds({ action_items: [two[1]] }) });
    expect([view.field.value(), view.writing.key, toasts]).toEqual(["second, unfin", `item-${R}`, ["Sent"]]);
    // and the dialog of the other one isn't shut by it
    await press(`cancel-item-${R}`);
    await press(`answer-${R}-0`);
    await show({ tabs: holds({ action_items: two }) });
    await press(`open-${Q}`);
    view.answer.text.set_value("anew");
    core.finish(core.running("action_item.answer"), {});
    await show({});
    expect([view.answer.overlay.is_open(), form().args[1], view.answer.text.value()]).toEqual([true, "Which one?", "anew"]);
    // asked anew while it was written: the words are there to be read, and go to no other question
    await show({ tabs: holds({ action_items: [item({ rev: 3, free_text: true })] }) });
    expect([form().args[1], said().includes("anew"), last(form(), "submit_disabled")]).toEqual(["This question is gone", true, true]);
    await press("open-agt_1-q-3");
    expect(view.answer.text.value()).toBe("");
  });

  test("an answer that the agent gets later says so, and one that nobody knows of is kept", async () => {
    await start(asked({}));
    core.on("action_item.answer", () => (core.show({ tabs: waits(["A"], undefined).tabs } as any), {}));
    await press(`answer-${Q}-0`);
    expect(toasts).toEqual(["It is sent later: its agent gets it when its turn ends"]);
    expect(said()).toEqual(expect.arrayContaining(["Queued", "Edit answer…", "The agent has not received this answer yet. Answer again to change it."]));
    await start(asked({}, { held_why: "parked" }));
    core.on("action_item.answer", () => (core.show({ tabs: asked({ state: { state: "answered", rev: 1, chosen: ["A"] } }, { held_why: "parked" }).tabs } as any), {}));
    await press(`answer-${Q}-0`);
    expect(toasts).toEqual(["It is sent later: its quota ran out"]);
    // the core ended in the middle of it
    await start(asked({ free_text: true }));
    core.on("action_item.answer", () => LATER);
    await write(`write-item-${Q}`, "maybe");
    core.restart();
    await core.clock.pass(5000);
    await settle();
    expect([sent.length, toasts, view.field.value()]).toEqual([1, ["It may have been done or not: look before you do it again."], "maybe"]);
  });

  test("todos: the open ones, the others on request", async () => {
    await start({ tabs: holds({ todos: [{ text: "Write", state: "pending" }, { text: "Build", state: "working", doing: "Building" }, { text: "Read", state: "done" }, { text: "Ask", state: "done" }] }) });
    expect(said()).toEqual(expect.arrayContaining(["2/4", "Write", "Building"]));
    expect(named("div").map((one) => last(one, "w"))).toContain("50%"); // the bar
    expect(said()).not.toContain("Read");
    await press("all-panel-tab_1-todos");
    expect(said()).toEqual(expect.arrayContaining(["Read", "Ask", "Hide 2 completed"]));
    await press("fold-panel-tab_1-todos");
    expect(said()).not.toContain("Write");
  });

  const modal = () => named("FormModal").find((one) => one.args[0] === view.details)!;
  const form = () => named("FormModal").find((one) => one.args[0] === view.answer.overlay)!;
  const facts = () => Object.fromEntries(named("KeyValueRow").map((one) => one.args));

  test("a panel's rows: what each says, folds away and does", async () => {
    const rows = [
      { id: "h", text: "Checks", heading: true, collapsed: true }, { id: "x", text: "Hidden", group: "h" },
      { id: "1", text: "lint", title: "Lint", badge: "red", tone: "danger", progress: 40, cost: "$0.42", copy: "npm run lint", opens: true, chips: [{ label: "fast" }], actions: [{ id: "fix", label: "Fix", asks_first: true }, { id: "tell", label: "Tell", prompt: "What?" }], details: { task: "Lint it", output: "3 errors", exit: { code: 1 }, skills: ["js"], tokens_in: 12_000, tokens_out: 950, context_used: 100_000, context_window: 200_000, worktree: "/w" } },
    ];
    await start({ tabs: holds({ panels: [{ panel: "checks", rev: 1, title: "Checks", rows }] }) });
    expect(said()).toEqual(expect.arrayContaining(["Checks", "Lint", "red"]));
    expect([said().includes("Hidden"), named("Section").map((one) => last(one, "count"))]).toEqual([false, [2]]);
    await pick("Checks");
    expect(said()).toContain("Hidden");
    await pick("Lint");
    expect(facts()).toEqual({ Details: "fast", Context: "100k of 200k tokens · 50%", Tokens: "12k in · 950 out", Cost: "$0.42", Skills: "js", Folder: "/w", "Exit code": "1" });
    expect(said()).toEqual(expect.arrayContaining(["Lint it", "3 errors", "Fix…"]));
    const act = { type: "panel.action", agent: "agt_1", panel: "checks", rev: 1, row: "1" };
    core.on("panel.action", ({ action }) => (action ? {} : { tab: "tab_7" }));
    const id = "row-tab_1:checks:1-";
    expect(await press(`${id}fix`)).toEqual([{ ...act, action: "fix" }]);
    expect(await press(`${id}default`)).toEqual([act, { type: "tab.focus", tab: "tab_7" }]); // the tab that it says to show
    expect(await write(`write-${id}tell`, "why")).toEqual([{ ...act, action: "tell", text: "why" }]);
    await press("copy-tab_1:checks:1");
    expect(copied).toEqual(["npm run lint"]);
    // a tab is shown only to who is still there
    core.on("panel.action", () => LATER);
    await press(`${id}default`);
    await show({ desk: { ...SEEN.desk, session: undefined, tab: undefined } });
    core.finish(core.running("panel.action"), { tab: "tab_7" });
    await settle();
    expect(sent).toEqual([act]);
    // what the core refuses from here is not offered
    await show({ desk: SEEN.desk, actions: { can: CAN.filter((one) => one !== "panel.action") } });
    expect([`${id}fix`, `write-${id}tell`].map(isOff)).toEqual([true, true]);
  });

  test("the panels are those of the agent in front; of all of them, beside a shell", async () => {
    const tabs = { ...holds({ todos: todos("Mine") }), ...holds({ todos: todos("Other's") }, "tab_2", "agt_2"), ...tab("tab_3", { kind: "shell", state: "at_prompt" }) };
    await start({ tabs, sessions: session("ses_1", ["tab_1", "tab_2", "tab_3"]), agents: { ...agent("agt_1"), ...agent("agt_2") } });
    const shown = () => ["Mine", "Other's"].map((text) => said().includes(text));
    expect(shown()).toEqual([true, false]);
    await show({ desk: { ...SEEN.desk, tab: "tab_2" } });
    expect(shown()).toEqual([false, true]);
    await show({ desk: { ...SEEN.desk, tab: "tab_3" } });
    expect(shown()).toEqual([true, true]);
  });

  const task = (n: number, more: object = {}) => ({ task: `task_${n}`, kind: "subagent", title: `Run ${n}`, started: Date.now() - 134_000, ...more });
  const works = (tasks: object[], others: object = {}) => ({ agents: { ...agent("agt_1", { tasks }), ...others } });
  const context = (used: number, more: object = {}) => ({ context: { used, window: 200_000, estimated: false, at: 1, ...more } });
  const scout = agent("agt_2", { parent: "agt_1", harness: "codex", tab: "tab_8", activity: { state: "working" }, model: "sonnet-5", thinking: "high", ...context(168_000), last_message: "Half way", tasks: [task(3, { title: "Reader", ended: Date.now(), outcome: { result: "done", warnings: [] } })] });

  test("the crew: a run with its steps, its time, its context, and how many there are", async () => {
    await start(works([task(2, { title: "Scout", agent: "agt_2" })], { ...scout, ...agent("agt_10", { parent: "agt_1", title: "Critic", activity: { state: "needs_user", ask: "ask_1" }, ...context(196_000) }), ...agent("agt_4", { parent: "agt_1", title: "Quiet one" }) }));
    expect(said()).toEqual(expect.arrayContaining(["Crew", "1 working · 1 waiting", "Scout", "2m", "sonnet-5 · high thinking · 1 step", "168k / 200k", "Reader", "Done", "Critic", "Waiting for you"]));
    expect(named("Row").map((one) => last(one, "label")).filter(Boolean)).toEqual(["Details for Scout", "Details for Reader", "Details for Quiet one", "Details for Critic"]);
    const ink = (text: string) => last(named("Text").find((one) => one.args[0] === text), "ink");
    expect([ink("168k / 200k"), ink("196k / 200k")]).toEqual(["warning", "danger"]);
    // whose context nobody knows has none, not one of 0 %
    expect(named("div").map((one) => last(one, "w")).filter((width) => /%$/.test(width))).toEqual(["84%", "98%"]);
    expect(ids().filter((id) => id.startsWith("all-"))).toEqual([]);
    await pick("Details for Quiet one");
    expect(facts()).toEqual({});

    await start(works([1, 2, 3, 4, 5].map((n) => task(n, n > 3 ? { ended: Date.now(), outcome: { result: "done", warnings: [] } } : {}))));
    expect(said()).not.toContain("Run 4");
    expect(last(control("all-panel-tab_1-crew"), "label")).toBe("View all 5 · 2 done");
    await press("all-panel-tab_1-crew");
    expect(said()).toContain("Run 5");
  });

  test("how a worker is: by its task's end, then by what its agent does", () => {
    const at = (activity: object, more = {}) => model.crewState({ task: { stalled: undefined, ...more }, agent: { activity } });
    const ended = (more: object) => model.crewState({ task: { ended: 1, ...more }, agent: { activity: { state: "working" } } });
    expect([{ outcome: { result: "failed" } }, { outcome: { result: "stopped" }, exit: { code: 0 } }, { exit: { code: 0 } }, { exit: { signal: 9 } }, {}].map((one) => ended(one)[1])).toEqual(["Failed", "Stopped", "Done", "Failed", "Ended"]);
    expect([at({ state: "working" }), at({ state: "waiting_on_background" }), at({ state: "working" }, { stalled: 5 }), at({ state: "needs_user" }, { stalled: 5 }), at({ state: "parked" })].map(([, word]) => word)).toEqual(["Working", "Working", "Stands still", "Waiting for you", "Waiting for its quota"]);
    expect([at({ state: "idle", after: "failed" }), at({ state: "idle" }), at({ state: "unknown" }), at({ state: "exited", outcome: { result: "lost" } })].map(([, word]) => word)).toEqual(["Failed", "Idle", "Not known", "Lost"]);
    // agents that name each other end
    const rows = { ...agent("agt_1", { parent: "agt_2" }), ...agent("agt_2", { parent: "agt_1" }) } as any;
    expect(model.crewOf(rows.agt_1, rows).map((one: any) => [one.key, one.steps])).toEqual([["agt_2", []]]);
  });

  test("a worker opens its details; only an agent that Deckhand started is stopped by itself", async () => {
    await start(works([task(2, { title: "Scout", agent: "agt_2", last_output: "line 1" })], scout));
    await pick("Details for Scout");
    expect(modal().args[1]).toBe("Scout");
    expect(facts()).toMatchObject({ Model: "sonnet-5", Thinking: "high", Context: "168k of 200k tokens · 84%" });
    expect(said()).toEqual(expect.arrayContaining(["codex", "Half way", "Latest output", "line 1", "Steps"]));
    expect(await press("detail-agt_2-stop")).toEqual([{ type: "agent.stop", agent: "agt_2" }]);
    expect(view.details.is_open()).toBe(false);
    await pick("Details for Scout");
    expect(await press("detail-agt_2-open")).toEqual([{ type: "tab.focus", tab: "tab_8" }]);
    await pick("Details for Scout");
    await pick("Details for Reader"); // its step, in the dialog
    expect([modal().args[1], ids().filter((id) => id.startsWith("detail-"))]).toEqual(["Reader", []]);
    // nothing is stopped from where that is refused
    await pick("Details for Scout");
    await show({ actions: { can: [] } });
    expect(["detail-agt_2-stop", "detail-agt_2-open"].map(isOff)).toEqual([true, true]);
    // it went while it was looked at
    await show({ agents: agent("agt_1") });
    expect(modal().args[1]).toBe("No longer listed");
  });

  test("background shells: what runs first, how each ended, and its details", async () => {
    const shell = (n: number, title: string, more: object = {}) => task(n, { kind: "command", title, ...more });
    await start(works([shell(1, "ls", { ended: Date.now(), exit: { code: 0 } }), shell(2, "npm run dev", { kind: "watch", last_output: "ready" }), shell(3, "cargo build", { stalled: 5 }), shell(4, "false", { ended: Date.now(), exit: { code: 1 } })]));
    expect(named("Icon").filter((one) => one.args[0] === "terminal").map((one) => last(one, "ink"))).toEqual(["info", "warning", "danger", "success"]);
    expect(said()).toEqual(expect.arrayContaining(["Background shells", "npm run dev", "Running · 2m", "Stands still · 2m", "Failed · 2m", "Done · 2m"]));
    await pick("Details for npm run dev");
    expect(modal().args[1]).toBe("Background shell");
    expect(facts()).toMatchObject({ Status: "Running", "Running for": "2m", Kind: "Watch", Shell: "task_2" });
    expect(said()).toContain("ready");
    await does(last(modal(), "on_submit"));
    expect(view.details.is_open()).toBe(false);
  });

  test("the time of what runs goes on while it is seen, and of nothing else", async () => {
    await start(works([task(1, { ended: Date.now() })]));
    expect(timers).toEqual([]);
    // a >1m task schedules a minute-scale timer; a new <1m task cancels it and reschedules sooner
    await start(works([task(1, { started: Date.now() - 65_000 })]));
    expect([timers.length, timers[0].ms > 5_000]).toEqual([1, true]);
    await show(works([task(1, { started: Date.now() - 65_000 }), task(2, { started: Date.now() - 5_000 })]));
    expect([timers.length, timers[0].ms <= 1_000]).toEqual([1, true]);
    // finishing all tasks or closing the sidebar cancels the pending timer
    await show(works([task(1, { ended: Date.now() })]));
    expect(timers).toEqual([]);
    await show(works([task(2, { started: Date.now() - 5_000 })]));
    expect(timers.length).toBe(1);
    await show({ navigation: { left_open: true, right_open: false, left_width: 280, right_width: 320, drawer_width: 400, drawer_pinned: false, sidebar: "projects", folded: [], sort: {} } });
    expect(timers).toEqual([]);
    await show({ navigation: { left_open: true, right_open: true, left_width: 280, right_width: 320, drawer_width: 400, drawer_pinned: false, sidebar: "projects", folded: [], sort: {} } });
    expect([timers.length, timers[0].ms <= 1_000]).toEqual([1, true]);
    timers[0].run();
    draw();
    expect(timers.length).toBe(2);
    expect([0, 59_999, 60_000, 3_720_000].map((ms) => model.elapsedOf({ started: 0 }, ms))).toEqual(["0s", "59s", "1m", "1h 02m"]);
    expect([500, 60_500, 119_000].map((now) => model.changesIn([{ started: 0 }], now))).toEqual([500, 59_500, 1000]);
  });

  test("Answer… shows all of a question, and sends nothing before Submit", async () => {
    await start(asked({ free_text: true, asked: { context: "Both pass.", otherwise: "I keep A." } }));
    expect(await press(`open-${Q}`)).toEqual([]);
    expect(form().args[1]).toBe("Which one?");
    expect(said()).toEqual(expect.arrayContaining(["Both pass.", "If you don't answer", "I keep A.", "Sends when idle", "1", "2"]));
    expect(last(form(), "submit_disabled")).toBe(true);
    await pick("1. A");
    await pick("2. B"); // one choice: the last
    expect([sent, last(form(), "submit_disabled")]).toEqual([[], false]);
    view.answer.text.set_value("but slowly");
    await does(last(form(), "on_submit"));
    expect(sent).toEqual([{ ...answered, chosen: [1], text: "but slowly" }]);
    expect([view.answer.overlay.is_open(), view.answer.text.value()]).toEqual([false, ""]);
  });

  test("the palette's way to it opens the first that waits, and says when there is none", async () => {
    await start(asked({}));
    setUi({ answer_open: true });
    await show({});
    expect([view.answer.overlay.is_open(), form().args[1], store.getState().ui.answer_open]).toEqual([true, "Which one?", null]);
    await start({}, { answer_open: true });
    expect(toasts).toEqual(["No question is open here"]);
  });

  test("an answer's words are as long as the core takes them, in bytes", async () => {
    await start({ ...asked({ asked: { options: undefined } }), agents: agent("agt_1", { activity: { state: "working" } }) });
    await press(`open-${Q}`);
    expect(said()).toContain("Queues for the next turn");
    for (const [text, refused] of [["é".repeat(2048), false], ["é".repeat(2048) + "a", true], ["  ", true]] as const) {
      view.answer.text.set_value(text);
      expect(last(form(), "submit_disabled")).toBe(refused);
    }
    // the agent took it back meanwhile
    await show({ tabs: holds({}) });
    expect(form().args[1]).toBe("This question is gone");
  });

  test("a document: its name and state, how many are open, and the project's tools", async () => {
    const doc = (id: string, view: string, more: object = {}) => tab(id, { kind: "doc", view, path: id, ...more }, { title: id });
    const pane = (tabs: string[], n: number) => ({ nodes: [{ kind: "pane", pane: `pane_${n}`, tabs }], focused: `pane_${n}` });
    const row = (rev: number, saved: number) => ({ doc_1: { doc: "doc_1", path: "/README.md", rev, saved, disk: "same", line_end: "lf", readonly: false, tabs: ["tab_5"], recovery: "kept" } });
    const tool = (name: string, on: boolean) => ({ tool: name, name, kind: "mcp", on, managed: true, locked: false, state: "loaded", everywhere: "inherit", here: "on", applies: "live", why: "project" });
    const views = { desk: { ...SEEN.desk, tab: "tab_5" }, sessions: session("ses_1", ["tab_1", "tab_5", "tab_6", "tab_7"]), tabs: { ...holds({ todos: todos("Mine") }), ...doc("tab_5", "page", { doc: "doc_1" }), ...doc("tab_6", "editor"), ...tab("tab_7", { kind: "changes", root: "/code/app" }) }, docs: row(4, 3), tools: tools({ tools: [tool("Search", true), tool("Off", false)] }), panes: { ses_1: { main: pane(["tab_1"], 1), files: pane(["tab_5", "tab_6", "tab_7"], 2) } } };
    await start(views);
    expect(said()).toEqual(expect.arrayContaining(["tab_5", "Modified", "2 open · 1 unsaved", "Project tools", "Search", "project"]));
    expect(said()).not.toContain("Off");
    expect(said()).not.toContain("Mine"); // an agent's workers are not a file's
    await press("tools-manage");
    expect(ran).toEqual(["show_tools"]);
    await show({ docs: row(4, 4) });
    expect([said().includes("Modified"), said().includes("2 open · 0 unsaved")]).toEqual([false, true]);
    await show({ desk: { ...SEEN.desk, tab: "tab_7" } });
    expect(said()).toContain("Mine"); // but its changes are looked at while it works
    // beside its agent it is of that one's work
    await start({ ...views, panes: { ses_1: { main: pane(["tab_1", "tab_5", "tab_6", "tab_7"], 1) } } });
    expect(said()).toContain("Mine");
    // what isn't known isn't said
    await start({ ...views, docs: undefined, tools: undefined });
    expect([said().includes("2 open"), said().includes("Modified"), said().filter((text) => text === "Not read yet").length]).toEqual([true, false, 1]);
    await start({ ...views, tools: tools({ problem: "torn" }) });
    expect(said()).toContain("Could not be read");
  });

  test("the Dry Dock that it works in, and what an edit there changes", async () => {
    const resource = (alias: string, live: boolean, more: object = {}) => ({ resource: { alias, method: live ? "symlink" : "copy", source: `/src/${alias}` }, live, ...more });
    const dock = { dock: "dock_a", name: "Trial", created: 1, project: "prj_1", resources: [resource("lib", true), resource("app", false)] };
    await start({ workspaces: workspaces({ docks: [{ ...dock, dock: "dock_b", name: "Other", project: "prj_2" }, dock] }) });
    expect(said()).toEqual(expect.arrayContaining(["Dry Dock: Trial", "lib/", "/src/app"]));
    expect(said().filter((text) => text === "Changes affect the original.").length).toBe(1);
  });

  test("the panes of mods that go beside the work are under it", async () => {
    const pane = (id: string, more: object = {}) => ({ id, title: id, kind: "panel", ...more });
    const installed = (id: string, state: string, panes: object[]) => ({ [id]: { about: { plugin: id, name: id, version: "1", state, package: "0".repeat(64), capabilities: [], errors: 0, adds: { actions: [], events: [], panes, link_handlers: [], services: [] } }, shown: { bars: [], styles: [], actions: [] }, data: {} } });
    await start({ plugins: { ...installed("clock", "running", [pane("main"), pane("page", { placement: "tab" }), pane("old", { kind: "terminal" })]), ...installed("off", "disabled", [pane("main")]) } });
    expect(named("ModSlot").map((one) => one.args)).toEqual([["mod-clock-main", { mod: "clock", pane: "main" }]]);
  });
});

/** A desk with something of everything. */
const FULL = {
  ...asked({ free_text: true, asked: { several: true } }, {
    action_items: [item({ free_text: true, asked: { several: true } }), item({ asked: { item: "p" } })], todos: [{ text: "a", state: "done" }, { text: "b", state: "pending" }],
    panels: [{ panel: "todos", rev: 1, title: "Own", rows: [{ id: "1", text: "a", opens: true, copy: "a" }, { id: "2", text: "b", badge: "x", actions: [{ id: "stop", label: "Stop", tone: "danger" }, { id: "say", label: "Say", prompt: "?" }] }] }],
  }),
  agents: { ...agent("agt_1", { tasks: [1, 2, 3, 4].map((n) => ({ task: `task_${n}`, kind: n === 4 ? "command" : "subagent", title: `T${n}`, started: 1, ...(n === 1 && { agent: "agt_2" }) })) }), ...agent("agt_2", { parent: "agt_1", harness: "pi", tab: "tab_8", activity: { state: "working" } }), ...agent("agt_3", { parent: "agt_1" }) },
};
const opens = async () => {
  for (const row of ["a", "b", "Details for T1"]) await pick(row);
};

test("no two of its controls share an id", async () => {
  await start(FULL);
  await opens();
  const drawn = ids();
  expect(drawn.filter((id, i) => drawn.indexOf(id) !== i)).toEqual([]);
});

test("whatever is pressed sends a command that the protocol has", async () => {
  await start(FULL);
  await opens();
  const pressed = ids().filter((id) => !isOff(id));
  const types = new Set<string>();
  for (const id of pressed) {
    await start(FULL); // (`settle` throws at what the engine can't read, or the caller may not send)
    await opens();
    if (control(id)!.component === "Checkbox") await tick(id, true), await press(`answer-${Q}`);
    else await press(id);
    if (id.startsWith("write-")) view.field.set_value("x"), view.field.fire("submit"), await show({});
    for (const { type } of sent) types.add(type);
  }
  expect([...types].sort()).toEqual(["action_item.answer", "agent.stop", "panel.action", "tab.focus"]);
});

test("every icon drawn is one the window has", async () => {
  const icons = new Set([...read("tests/library-icons.txt").split("\n"), ...readdirSync(`${ROOT}assets/icons`).map((file) => file.replace(".svg", ""))]);
  await start(FULL);
  await opens();
  const drawn = draw().flatMap((one) => [...(one.component === "Icon" ? [one.args[0]] : one.component === "IconButton" ? [one.args[1]] : []), ...one.calls.filter(({ name }) => name === "icon").map(({ args }) => args[0])]);
  expect(drawn.length).toBeGreaterThan(10);
  expect(drawn.filter((name) => !icons.has(name))).toEqual([]);
});
