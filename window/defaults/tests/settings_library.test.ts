// Settings: the Tool Library, the instructions and the project setups. (What draws them: settings_core.ts.)
import { beforeEach, describe, expect, test } from "bun:test";
import { readdirSync, readFileSync } from "node:fs";
import type { AdoptReply, AdoptionsReply, AgentProfileListReply, InstructionPlanReply, TemplateReply, ToolsReply, Inherited, InstructionRow, PlacedChoice, ToolPlace, ToolRule } from "../../../schema/v2/protocol.gen.js";
import { all, type Drawn, last, ROOT, STATES } from "./load";
import { changes as asked, copied, core, cx, draw, escape, field, fill, focus, LATER, model, named, old, open, press, refuse, SEEN, sent, settle, setUi, show, start, sure, toasts, view } from "./settings_core";
const { TABS, index } = model;

// ---- a small library, that does what it is told ----

type There = { on: boolean; why: ToolRule };
type Tool = { tool: string; kind: string; on: boolean; why?: ToolRule; at?: Record<string, There>; more?: object };
const key = (place: ToolPlace) => ("project" in place ? place.project : "chats" in place ? "chats" : "default");
const place = (id: string) => (id === "default" ? { default: true } : id === "chats" ? { chats: true } : { project: id }) as ToolPlace;
const TOOLS = (): Tool[] => [
  { tool: "skill:draft", kind: "skills", on: true, why: "lock", at: Object.fromEntries(["chats", "prj_1", "prj_2"].map((id) => [id, { on: true, why: "lock" }])) },
  { tool: "skill:review", kind: "skills", on: true, at: { chats: { on: false, why: "project" } } },
  { tool: "subagent:worker", kind: "subagents", on: true }, { tool: "subagent:mine", kind: "subagents", on: true },
  { tool: "prompt:pi:go", kind: "prompts", on: true, more: { origin: "/p/go.md", owner: "pi", state: "pending_reload" } },
  { tool: "extension:model-rules", kind: "extensions", on: true, at: { prj_1: { on: true, why: "project" } } },
];
let tools: Tool[], unread: string[], managed: Record<string, Inherited>, changed: number, files: InstructionRow[], backups: object[], profiles: object[];
const there = ({ on, why = "global", at = {} }: Tool, id: string): There => (id === "default" ? { on, why } : at[id] ?? { on, why });
const everywhere = () => ["default", "chats", ...places];
let places: string[];
/** What the core says of its tools in a place, and with `compare` in every one but those that it can't read. */
const read = ({ place: at = place("default"), compare }: { place?: ToolPlace; compare?: boolean }) => ({
  tools: tools.map((one) => {
    const { on, why } = there(one, key(at));
    return { tool: one.tool, name: one.tool.split(":").at(-1)!, kind: one.kind, on, managed: true, locked: why === "lock", state: "configured", everywhere: "inherit", here: why === "project" ? (on ? "on" : "off") : "inherit", applies: "next_start", why, ...one.more };
  }),
  managed_only: { everywhere: managed.default === "on", here: managed[key(at)] ?? "inherit", on: (managed[key(at)] ?? managed.default) === "on" },
  ...(compare && { compare: tools.flatMap((one) => everywhere().filter((id) => !unread.includes(id)).map((id) => ({ tool: one.tool, place: place(id), ...there(one, id) }))) }),
}) as ToolsReply;
const change = (): { change: `chg_${number}` } => ((changed += 1), show({ atlas: { last_change: `chg_${changed}` } }), { change: `chg_${changed}` });
function activate(choices: readonly PlacedChoice[]) {
  for (const { tool, set, place } of choices) {
    const [one, id] = [tools.find((it) => it.tool === tool)!, key(place)];
    if (id === "default") one.on = set === "on";
    else if (set === "inherit") delete one.at?.[id];
    else (one.at ??= {})[id] = { on: set === "on", why: "project" };
  }
}

const file = (id: string, more: object = {}): InstructionRow => ({ target: id === "global" ? { kind: "everyone" } : { kind: "harness", harness: id }, mode: "inherit", text: "", tokens: 0, read_only: false, warnings: [], ...more }) as InstructionRow;
const H = (letter: string) => letter.repeat(64);
const PLAN = { harness: "claude", layers: [{ kind: "shared", delivery: "managed", bytes: 8, path: "/d/shared.md", hash: H("a") }, { kind: "native", delivery: "native", bytes: 9, path: "/n/CLAUDE.md", hash: H("b"), reason: "It is its own" }], conflicts: ["Both name a style"], applies: "next_start", text: "Be kind.", digest: H("c"), up_to_date: false, written: 1000, change: "chg_77", stale: "The shared text changed" };
const FOUND = { name: "CLAUDE.md", source: "/n/CLAUDE.md", to: "/d/shared.md", can_archive: true, archived: false };
const CHOICES = [{ tool: "skill:review", set: "on" }, { tool: "extension:x", set: "off" }];
const SETUPS = [{ template: "tpl_1", rev: 3, name: "Reviewer", harness: "antigravity", model: "opus", choices: CHOICES }, { template: "tpl_2", rev: 1, name: "Plain", harness: "pi", choices: [] }];
const LINK = { place: { project: "prj_2" }, template: "tpl_1", applied_rev: 2, applied: ["skill:review"], blocked: ["extension:x"], overridden: [], changes: [{ tool: "extension:x", set: "off", why_not: "policy" }] };
const TOOLS_VIEW = { place: { project: "prj_1" }, harnesses: [], tools: [], managed_only: { everywhere: false, here: "inherit", on: false }, instruction_files: [{ name: "AGENTS.md", there: true, path: "/code/one/AGENTS.md" }, { name: "CLAUDE.md", there: false, path: "/code/one/CLAUDE.md" }], templates: SETUPS, links: [LINK] };
const skill = (id: string, more: object = {}) => ({ skill: id, description: `Does ${id}`, version: 3, status: "active", origin: "user", by_agent: false, locked: false, pinned: false, uses: 0, files: { count: 0, bytes: 0, trusted: true, changed: false }, atlas_may_change: false, scope: { all: true }, path: `/s/${id}/SKILL.md`, ...more });
const profile = (role: string, more: object = {}) => ({ role, scope: { kind: "everywhere" }, builtin: false, customized: false, read_only: false, fields: { description: `Is ${role}` }, tokens: 10, path: `/a/${role}.md`, hash: H("d"), problems: [], ...more });
const native = (kind: string, name: string, more: object = {}) => ({ kind, name, harness: "claude", in_deckhand: false, can_archive: false, ...more });
const LIBRARY = { skills: [skill("review"), skill("draft")], profiles: [profile("worker", { builtin: true, customized: true }), profile("mine", { builtin: true })], native: [native("mcp_server", "docs", { path: "/n/.claude.json" }), native("plugin", "lint", { on: false }), native("plugin", "odd")], refreshing: false };
const CAN = ["agent.extension", "file.create", "library.tool_activate", "library.tool_policy", "library.instructions_set", "library.instructions_adopt", "library.instruction_plan", "library.instruction_apply", "library.template_save", "library.template_apply", "library.template_sync", "library.template_unlink", "library.adoption_restore", "library.adoption_purge", "agent.profile.list", "agent.profile.set", "ledger.undo"];
/** What anyone may who sees the pages: a command that isn't in `actions` never leaves the window. */
const LOOKS = ["view.focus", "agent.rule.list", "agent.start", "grant.list", "ledger.list", "file.open", "library.tools", "library.instructions", "library.adoptions"];
const NOTHING = Object.fromEntries([...Object.keys(SEEN), "tools", "library", "actions"].map((name) => [name, undefined]));

async function begin(views: object = {}) {
  [tools, unread, managed, changed, places, profiles] = [TOOLS(), [], {}, 40, ["prj_1", "prj_2"], [profile("worker", { builtin: true, customized: true, default_text: "As shipped" })]];
  files = [file("global", { text: "Be kind.", hash: H("1") }), file("pi", { mode: "append", text: "Pi.", hash: H("2") }), file("claude"), file("codex", { mode: "replace", warnings: ["said_twice"] }), file("antigravity"), file("copilot", { read_only: true, note: "A newer Deckhand wrote it" })];
  backups = [{ backup: "adopt_1", name: "CLAUDE.md", kind: "instructions", at: 1000, archived: true, source: "/n/CLAUDE.md", harness: "claude" }, { backup: "adopt_2", name: "own", kind: "skill", at: 1000, archived: true }, { backup: "adopt_3", name: "AGENTS.md", kind: "instructions", at: 1000, archived: true, restored: 2000 }];
  await start({ tools: TOOLS_VIEW, library: LIBRARY, actions: { can: [...LOOKS, ...CAN] }, ...views });
  core.on("library.tools", read);
  core.on("library.tool_activate", ({ choices }) => (activate(choices), change()));
  core.on("library.tool_policy", ({ managed_only, place }) => ((managed[key(place)] = managed_only), change()));
  core.on("agent.profile.list", () => ({ profiles, native: [], templates: [] }) as AgentProfileListReply);
  core.on("agent.profile.set", ({ role }) => ({ role, path: `/a/${role}.md`, ...change() }));
  core.on("library.instructions", () => ({ files, native: [] }));
  core.on("library.instructions_set", () => ({ path: "/d/x.md", bytes: 1, ...change() }));
  core.on("library.instruction_plan", ({ harness }) => ({ plans: [{ ...PLAN, harness }] }) as InstructionPlanReply);
  core.on("library.instruction_apply", ({ which }) => ({ plans: [{ ...PLAN, ...which, up_to_date: true }] }) as InstructionPlanReply);
  core.on("library.instructions_adopt", ({ digest }) => ({ items: [FOUND], digest: H("e"), done: Boolean(digest) }) as AdoptReply);
  core.on("library.adoptions", () => ({ backups }) as AdoptionsReply);
  core.on("library.template_save", ({ template = "tpl_9" }) => ({ template, rev: 4 }));
  core.on("library.template_apply", ({ template }) => ({ template, rev: 3, links: [{ ...LINK, place: { project: "prj_1" } }] }) as TemplateReply);
  core.on("library.template_sync", ({ template }) => ({ template, rev: 3, links: [LINK] }) as TemplateReply);
  core.on("library.template_unlink", change);
  core.on("ledger.undo", ({ what }) => ({ undone: ["change" in what ? what.change : "chg_1"], skipped: [] }));
  core.on("file.open", () => ({ tab: "tab_1", session: "ses_1" }));
  core.on("file.create", ({ path }) => ({ path }));
}
beforeEach(() => begin());

// ---- what is on screen ----

const READS = ["library.tools", "library.instructions", "library.adoptions", "agent.rule.list", "agent.profile.list"];
const changes = () => asked().filter(({ type }) => !READS.includes(type));
const set = (...choices: [string, string, string][]) => ({ type: "library.tool_activate", choices: choices.map(([at, tool, set]) => ({ tool, set, place: place(at) })) });
const ids = () => draw().filter((one) => ["Button", "IconButton", "Switch", "SegmentedControl", "Tabs", "SettingRow"].includes(one.component)).map((one) => one.args[0]);
const texts = () => named("Text").map(({ args }) => args[0]);
const pills = () => named("StatusPill").map(({ args }) => args[1]);
const one = (id: string) => [...named("Switch", id), ...named("Button", id), ...named("IconButton", id)][0];
const off = (id: string) => last(one(id), "disabled");
const on = (id: string) => last(one(id), "checked");
const flip = async (id: string, to: boolean) => (last(one(id), "on_change")(to, cx), await settle());
const choose = async (id: string, label: string) => {
  const [control] = [...named("SegmentedControl", id), ...named("Tabs", id)];
  last(control, "on_select")(control.args[1].findIndex((own: string) => own.startsWith(label)), cx);
  await settle();
};
/** The rows of the list on the left; `go` presses the one whose words begin so. */
const list = () => named("ListDetailShell")[0].calls.filter(({ name }) => name === "row").flatMap(({ args }) => all(args[0])).filter((it) => it.component === "Row" && last(it, "on_click"));
const labels = () => list().map((it) => last(it, "label"));
const go = async (label: string) => {
  const row = list().find((it) => last(it, "label").startsWith(label));
  if (!row) throw new Error(`${label} is not in ${labels()}`);
  last(row, "on_click")({}, cx);
  await settle();
};
const bulk = () => ["everywhere-on", "everywhere-off"].map((id) => !off(id));
const tip = () => last(one("everywhere-off"), "tooltip");
const review = async () => (await open("library"), await go("review"));
const setups = async (project: string) => (await open("tools/Project setups"), view.scope.set_value(project), view.turn(cx, {}), await settle(), void (sent.length = 0));
const onScreen = async (project?: string) => (show({ sessions: { ses_1: { ...SEEN.sessions!.ses_1, project } }, tools: { place: place(project ?? "chats") } }), await settle());

describe("who has what", () => {
  test("a tool has every place beside it, each with a switch of its own", async () => {
    await review();
    expect(labels().filter((label) => /, on in/.test(label))).toEqual(["draft, on in 3 of 3", "review, on in 2 of 3"]);
    expect(named("Switch").map(({ args }) => args[0])).toEqual(["default-on", "place-chats-on", "place-prj_1-on", "place-prj_2-on"]); // (the other machine's is not here)
    expect([on("default-on"), on("place-chats-on"), on("place-prj_1-on"), pills()]).toEqual([true, false, true, ["Set here"]]);
    expect(ids().filter((id) => /^place-.*-inherit$/.test(id))).toEqual(["place-chats-inherit"]); // only what was set there has a way back
    await flip("default-on", false);
    await flip("place-prj_2-on", true);
    await press("place-chats-inherit");
    expect(changes()).toEqual([set(["default", "skill:review", "off"]), set(["prj_2", "skill:review", "on"]), set(["chats", "skill:review", "inherit"])]);
    expect([on("place-prj_2-on"), on("place-prj_1-on"), old]).toEqual([true, false, []]);
  });

  test("only the actions offered now can undo or open a tool's file", async () => {
    await review();
    await flip("place-prj_1-on", false);
    await go("Prompts");
    await press("tool-more");
    expect([off("undo"), off("tool-open")]).toEqual([false, false]);
    show({ actions: { can: LOOKS } });
    await settle();
    expect([off("undo"), off("tool-open")]).toEqual([true, false]);
    show({ actions: { can: LOOKS.filter((command) => command !== "file.open") } });
    await settle();
    expect(off("tool-open")).toBe(true);
    await go("MCP servers");
    expect(off("mcp_server-0-open")).toBe(true);
  });

  test("all of the places at once: only what differs is sent, in one change with one Undo", async () => {
    await review();
    await flip("place-prj_1-on", false);
    await press("everywhere-on");
    await press("undo");
    await press("everywhere-off");
    await press("everywhere-inherit");
    const it = "skill:review";
    expect(changes().slice(1)).toEqual([set(["chats", it, "on"], ["prj_1", it, "on"]), { type: "ledger.undo", what: { kind: "change", change: "chg_42" } }, set(["default", it, "off"], ["chats", it, "off"], ["prj_1", it, "off"]), set(["chats", it, "inherit"], ["prj_1", it, "inherit"])]);
    // one that is locked has nothing to switch, and says so
    await go("draft");
    expect([named("Switch").every((it) => last(it, "disabled")), bulk(), texts().filter((text) => text === "Locked").length]).toEqual([true, [false, false], 4]);
  });

  test("what is not known is not taken for the default: nothing is done to all places before each is", async () => {
    core.on("library.tools", () => LATER);
    await open("library");
    expect([named("EmptyState")[0].args[0], last(named("EmptyState")[0], "description")]).toEqual(["Skills", "Reading them…"]);
    unread = ["prj_2"];
    core.finish(core.running("library.tools"), read({ compare: true }));
    await settle();
    await go("review, on in Some");
    expect([texts().includes("On in 1 of 3 · 1 could not be read"), texts().includes("Could not be read"), on("place-prj_2-on"), off("place-prj_2-on"), bulk(), tip()]).toEqual([true, true, false, true, [false, false], "It could not be read in every place."]);
    // nor is a hidden one passed over
    show({ projects: { prj_2: { ...SEEN.projects!.prj_2, hidden: true } } });
    await settle();
    expect([bulk(), ids().includes("place-prj_2-on")]).toEqual([[false, false], true]);
    // told, it goes by the default like any other, and is not listed for that
    [unread, places] = [[], ["prj_1", "prj_2"]];
    core.on("library.tools", read);
    view.refresh();
    expect([bulk(), tip()]).toEqual([[false, false], "Reading where it is on…"]);
    await settle();
    expect([bulk(), ids().includes("place-prj_2-on")]).toEqual([[true, true], false]);
    // one that comes is asked about first
    core.on("library.tools", () => LATER);
    show({ projects: { prj_5: { ...SEEN.projects!.prj_1, project: "prj_5", name: "Five", folder: "/code/five" } } });
    await settle();
    expect([bulk(), on("place-prj_5-on"), texts().includes("Reading where it is on…")]).toEqual([[false, false], false, true]);
    places.push("prj_5");
    core.finish(core.running("library.tools"), read({ compare: true }));
    await settle();
    expect([bulk(), on("place-prj_5-on")]).toEqual([[true, true], true]);
    // opened again, what was known before is no longer
    await escape();
    core.on("library.tools", () => LATER);
    await open("library");
    expect([named("EmptyState").length, named("Switch"), ids().filter((id) => /^everywhere-/.test(id))]).toEqual([1, [], []]);
  });

  test("all places are looked at again right before: when they are not what was shown nothing is sent, and it takes a second press", async () => {
    await review();
    tools[1].at!.prj_2 = { on: true, why: "template" }; // done elsewhere, and nobody told
    await press("everywhere-off");
    expect([changes(), toasts, texts().includes("From its setup")]).toEqual([[], [["Nothing was changed: where it is on is not as it was shown, or could not be read. Look again.", "warning"]], true]);
    await press("everywhere-off");
    expect(changes()).toEqual([set(["default", "skill:review", "off"], ["prj_2", "skill:review", "off"])]);
    // nor when it can't be read then, or Settings was closed before that
    core.on("library.tools", () => refuse("busy"));
    await press("everywhere-on");
    expect([changes().length, named("EmptyState")[0].args[0]]).toEqual([1, "The tools cannot be read"]);
    core.on("library.tools", read);
    await review();
    core.on("library.tools", () => LATER);
    await press("everywhere-on");
    await escape();
    core.finish(core.running("library.tools"), read({ compare: true }));
    await settle();
    expect(changes()).toEqual([]);
  });

  test("a hidden project arriving during the comparison invalidates the press", async () => {
    await review();
    core.on("library.tools", () => LATER);
    await press("everywhere-off");
    const first = core.running("library.tools");
    show({ projects: { prj_6: { ...SEEN.projects!.prj_1, project: "prj_6", name: "Six", hidden: true } } });
    await settle();
    places.push("prj_6");
    const next = core.runningAll("library.tools").find((id) => id !== first)!;
    core.finish(next, read({ compare: true }));
    await settle();
    core.finish(first, read({ compare: true }));
    await settle();
    expect(changes()).toEqual([]);
    expect(toasts.at(-1)?.[0]).toContain("Six");
    core.on("library.tools", read);
    await press("everywhere-off");
    expect(changes()).toEqual([set(["default", "skill:review", "off"])]);
  });

  test("a changed source with the same bulk command still needs another press", async () => {
    await review();
    tools[1].at!.chats = { on: false, why: "template" };
    await press("everywhere-off");
    expect(changes()).toEqual([]);
    expect(texts()).toContain("From its setup");
    expect(toasts.at(-1)?.[0]).toContain("Chats");
    await press("everywhere-off");
    expect(changes()).toEqual([set(["default", "skill:review", "off"])]);
  });

  test("while one change is under way there is no other, and a refusal leaves the switch as it was", async () => {
    await review();
    core.on("library.tool_activate", () => LATER);
    await flip("place-prj_1-on", false);
    expect([...["default-on", "place-prj_2-on", "place-chats-inherit"].map(off), ...bulk()]).toEqual([true, true, true, false, false]);
    core.finish(core.running("library.tool_activate"), refuse("not_now", "The file changed"));
    await settle();
    expect([toasts, on("place-prj_1-on"), off("place-prj_1-on")]).toEqual([[["The file changed", "danger"]], true, false]);
    // nor is there less to undo for it, or for what was only looked at
    core.on("library.tool_activate", ({ choices }) => (activate(choices), change()));
    await flip("place-prj_1-on", false);
    core.on("library.tool_activate", () => refuse("busy"));
    await flip("place-prj_2-on", false);
    await press("tool-more");
    view.do(cx, { type: "library.instruction_plan", harness: "claude" });
    await settle();
    await press("undo");
    expect(changes().at(-1)).toEqual({ type: "ledger.undo", what: { kind: "change", change: "chg_41" } });
  });

  test("what an extension of Deckhand's is by default is its setting, which no Undo is for: it is never changed with the others", async () => {
    core.on("agent.extension", () => ((tools[5].on = false), {}));
    await open("library");
    await go("Extensions");
    expect([labels().includes("GPT model rules, on in 3 of 3"), off("everywhere-off"), tip()]).toEqual([true, true, "Switch its default off first: Undo is only for what is set for each place."]);
    await flip("place-prj_1-on", false);
    expect(view.undoable).toBe(true);
    await flip("default-on", false);
    expect([changes(), view.undoable]).toEqual([[set(["prj_1", "extension:model-rules", "off"]), { type: "agent.extension", harness: "pi", extension: "model-rules", on: false }], false]);
  });

  test("one that is for some projects says where it is not, and who gets it is changed where it is edited", async () => {
    Object.assign(tools[1], { on: false, why: "restricted", at: { prj_2: { on: true, why: "global" } }, more: { reason: "only for some" } });
    show({ library: { ...LIBRARY, skills: [skill("review", { scope: { projects: ["prj_2"] } })] } });
    await review();
    expect([texts().filter((text) => text === "Not allowed here").length, texts().includes("On in 1 of 3"), on("place-prj_2-on"), bulk()]).toEqual([2, true, true, [false, true]]);
    await press("everywhere-off");
    expect(changes()).toEqual([set(["prj_2", "skill:review", "off"])]);
    // a prompt of Deckhand's is not where a project has its own of that name
    tools[4].at = { prj_2: { on: false, why: "restricted" } };
    change();
    await settle();
    await go("Prompts");
    expect([on("place-prj_1-on"), on("place-prj_2-on"), off("place-prj_2-on"), texts().includes("On in 2 of 3")]).toEqual([true, false, true, true]);
    await go("Skills");
    await go("review");
    await press("tool-limit");
    expect([view.page, TABS.tools[view.tab], view.finder.value()]).toEqual(["tools", "Skills & prompts", "review"]);
  });

  test("a starting point says so: whether it was changed, what it comes with, and the way back to that", async () => {
    await open("library");
    await go("Subagents");
    await go("mine");
    await press("tool-more");
    expect([pills(), ids().filter((id) => /^profile-0/.test(id))]).toEqual([["Starting point"], ["profile-0-edit"]]);
    await go("worker");
    await press("tool-more");
    expect([pills(), texts().includes("As shipped")]).toEqual([["You changed it"], false]);
    await press("profile-0-original");
    expect(texts()).toContain("As shipped");
    await press("profile-0-original");
    expect(texts()).not.toContain("As shipped");
    profiles = [];
    await press("profile-0-original");
    expect(view.original).toBeNull(); // the core has none of it
    await press("profile-0-reset");
    expect([changes(), view.sure.is_open()]).toEqual([[], true]);
    await sure();
    expect(changes()).toEqual([{ type: "agent.profile.set", role: "worker", scope: { kind: "everywhere" }, reset: true, hash: H("d") }]);
    await press("profile-0-edit");
    expect([view.page, TABS.tools[view.tab], view.finder.value()]).toEqual(["tools", "Subagents", "worker"]);
  });

  test("subagents of one name in two projects are each their own project's", async () => {
    tools = [{ tool: "profile:project:review", kind: "subagents", on: false, why: "missing", at: { prj_1: { on: true, why: "global" }, prj_2: { on: true, why: "global" } } }];
    const own = (project: string) => profile("review", { scope: { kind: "project", project }, fields: { description: `Reviews ${project}` } });
    show({ library: { ...LIBRARY, profiles: [own("prj_1"), own("prj_2"), { ...own("prj_1"), archived: 1000, fields: { description: "Gone" } }] } });
    await open("library");
    await go("Subagents");
    await press("tool-more");
    expect([texts().includes("2 projects each have their own"), ids().filter((id) => /^profile-\d-edit/.test(id)), ids().includes("default-on")]).toEqual([true, ["profile-0-edit", "profile-1-edit"], false]);
    for (const [name, mine, other] of [["One", "prj_1", "prj_2"], ["Two", "prj_2", "prj_1"]]) {
      await open("project_tools");
      await go(name);
      await choose("place-kinds", "Subagents");
      expect([texts().includes(`Reviews ${mine}`), texts().includes(`Reviews ${other}`), texts().includes("Gone")]).toEqual([true, false, false]);
    }
  });

  test("all the project tool categories remain reachable when the detail pane narrows", async () => {
    await open("project_tools");
    const labels = named("Tabs", "place-kinds")[0].args[1];
    const resize = last(named("div").find((one) => last(one, "id") === "settings-detail"), "on_size_change");
    resize({ width: 350 }, cx);
    expect(named("Button").filter(({ args }) => args[0].startsWith("place-kinds-")).map((one) => last(one, "label"))).toEqual(labels);
    await press(`place-kinds-${labels.length - 1}`);
    resize({ width: 800 }, cx);
    expect(last(named("Tabs", "place-kinds")[0], "index")).toBe(labels.length - 1);
  });

  test("what the agents keep themselves is only shown, and what is not known of it is said", async () => {
    await open("library");
    await go("MCP servers");
    await press("mcp_server-0-remove");
    expect(copied).toEqual(["claude mcp remove --scope user docs"]);
    await go("Plugins");
    expect(last(named("SettingRow", "plugin-0")[0], "description")).toContain("/plugin in a Claude Code tab");
    expect(named("SettingRow", "plugin-0")[0].args[1]).toBe("Off in Claude Code");
    await go("odd");
    expect(named("SettingRow", "plugin-1")[0].args[1]).toBe("Not known whether it is on in Claude Code");
    await go("MCP servers");
    await press("mcp_server-0-open");
    expect([changes(), view.shell.is_open()]).toEqual([[{ type: "file.open", path: "/n/.claude.json" }], false]);
  });
});

describe("a place, and its tools", () => {
  test("the library by project; what is chosen there, and the policy", async () => {
    await open("library");
    await choose("library-by", "By project");
    expect(labels()).toEqual(["All settings", "Add and edit tools", "Defaults", "Chats, 1 set here", "One, 1 set here", "Two"]);
    sent.length = 0;
    await go("Two");
    expect(sent).toEqual([{ type: "library.tools", place: { project: "prj_2" }, compare: true }]);
    await flip("tool-1-on", false);
    await flip("tools-policy-on", true);
    await press("tools-policy-inherit");
    await go("Defaults");
    await flip("tool-1-on", false);
    await flip("tools-policy-on", true);
    const policy = (managed_only: string, at: string) => ({ type: "library.tool_policy", managed_only, place: place(at) });
    expect(changes()).toEqual([set(["prj_2", "skill:review", "off"]), policy("on", "prj_2"), policy("inherit", "prj_2"), set(["default", "skill:review", "off"]), policy("on", "default")]);
    await go("Chats"); // which the core has no policy for
    expect([off("tools-policy-on"), on("tools-policy-on")]).toEqual([true, true]);
    // a project that goes while it is shown leaves the defaults
    await go("Two");
    show({ projects: { prj_2: undefined } });
    await settle();
    expect([view.placed, view.kit === undefined]).toEqual([0, false]);
  });

  test("a project's are its own alone: what it has, what was set there, and what it can have", async () => {
    const at = (on: boolean, why: ToolRule) => ({ on, why, at: {} });
    tools = [["a", at(true, "global")], ["b", at(false, "project")], ["c", at(false, "global")], ["d", at(false, "restricted")], ["e", at(false, "missing")]].map(([name, more]) => ({ tool: `skill:${name}`, kind: "skills", ...(more as ReturnType<typeof at>) }));
    setUi({ settings_open: true, settings_page: "project_tools" });
    await settle();
    expect([view.page, sent.filter(({ type }) => type === "library.tools"), old]).toEqual(["project_tools", [{ type: "library.tools", place: { project: "prj_1" } }], []]);
    expect([texts().includes("Tools in One"), named("Switch").map(({ args }) => args[0])]).toEqual([true, ["tool-0-on", "tool-1-on", "tool-3-on", "tools-policy-on"]]); // `c` is to be added, and `e` is another project's
    await flip("tool-0-on", false);
    await press("tool-1-inherit");
    await press("tool-2-add");
    expect(changes()).toEqual([set(["prj_1", "skill:a", "off"]), set(["prj_1", "skill:b", "inherit"]), set(["prj_1", "skill:c", "on"])]);
    tools = TOOLS();
    await go("Chats");
    await flip("tool-1-on", true);
    expect(changes().at(-1)).toEqual(set(["chats", "skill:review", "on"]));
    await press("project-tools-library");
    expect([view.page, view.by]).toEqual(["library", "tool"]);
  });

  test("they are those of what is on screen: a chat's are Chats', another machine's are not here, and none is not unread", async () => {
    await open("project_tools");
    await onScreen(undefined);
    expect([texts().includes("Tools in Chats"), sent.at(-1)]).toEqual([true, { type: "library.tools", place: { chats: true } }]);
    const title = () => named("EmptyState").map(({ args }) => args[0]);
    await onScreen("prj_3@00000000000000a2");
    expect([title(), named("Switch")]).toEqual([["Far is on another machine"], []]);
    show({ desk: { session: undefined, project: undefined } });
    await settle();
    expect(title()).toEqual(["Choose a project"]);
    core.show({ projects: null });
    await settle();
    expect(title()).toEqual(["Not read yet"]);
  });

  test("Project Settings leads to the tools of the project that is chosen there, a hidden one too, and back", async () => {
    show({ projects: { prj_2: { ...SEEN.projects!.prj_2, hidden: true } } });
    await open("project");
    await go("Two");
    await press("project-tools-open");
    expect([view.page, texts().includes("Tools in Two"), list().filter((it) => last(it, "selected")).map((it) => last(it, "label"))]).toEqual(["project_tools", true, ["Two"]]);
    await flip("tool-1-on", false);
    expect(changes()).toEqual([set(["prj_2", "skill:review", "off"])]);
    await press("project-tools-settings");
    expect([view.page, view.planTarget.id]).toEqual(["project", "prj_2"]);
  });

  test("an answer of the place that was left is not shown for the next", async () => {
    core.on("library.tools", ({ place: at }) => (key(at!) === "prj_1" ? LATER : read({ place: at })));
    await open("project_tools");
    await go("Two");
    core.finish(core.running("library.tools"), { ...read({}), tools: [] });
    await settle();
    expect([view.projectTools.project, view.kit.tools.length]).toEqual(["prj_2", 6]);
    // nor are its tools, while the next is read
    await go("One");
    expect([named("Switch"), texts().includes("Reading them…")]).toEqual([[], true]);
    // and while a page turn (`settings_page`) is in flight, an earlier core focus does not jump back
    core.on("view.focus", () => LATER);
    setUi({ settings_page: "instructions" });
    await settle();
    focus("settings:library");
    await settle();
    expect(view.page).toBe("instructions");
    core.finish(core.running("view.focus"), {});
    await settle();
    expect(view.page).toBe("library");
  });

  test("of a long list a page is shown, and more when asked", async () => {
    tools = Array.from({ length: 800 }, (_, i) => ({ tool: `skill:s${String(i).padStart(3, "0")}`, kind: "skills", on: true }));
    await open("library");
    const rows = () => labels().filter((label) => /, on in/.test(label)).length;
    expect(rows()).toBe(25);
    await press("page-library-0");
    expect(rows()).toBe(50);
    await go("s049");
    expect([view.chosen, rows()]).toEqual(["skill:s049", 50]);
    view.finder.set_value("s0");
    expect(rows()).toBe(25); // from its start again
    const from = Bun.nanoseconds();
    view.render(cx);
    expect((Bun.nanoseconds() - from) / 1e6).toBeLessThan(200);
    await open("project_tools");
    await press("page-place-tools");
    expect(named("Switch").length).toBe(51);
  });
});

describe("the instructions", () => {
  const row = (id: string) => named("Row").map((drawn) => all({ drawn })).findLast((items) =>
    items.some(({ component }) => component === "Text") && items.some(({ component, args }) => component === "Button" && args[0] === `instructions-${id}-edit`),
  )!.filter(({ component }) => ["Badge", "StatusPill", "Text"].includes(component)).map(({ component, args }) => args[component === "StatusPill" ? 1 : 0]);
  const save = (harness: object, more: object) => ({ type: "library.instructions_set", harness, ...more });

  test("each agent's own says how it goes with the shared ones, and one that gets nothing is warned about", async () => {
    await open("instructions");
    expect([row("pi"), row("codex"), off("instructions-copilot-edit")]).toEqual([["pi", "The shared ones, then its own", "Append"], ["Codex", "Only its own", "Gets no rules", "Replace"], true]);
    for (const text of ["2 agents have their own", "AGENTS.md", "The agent's own file may say the same again.", "A newer Deckhand wrote it"]) expect(texts()).toContain(text);
    await press("instructions-pi-edit");
    field("mode").set_value("replace");
    const warned = () => texts().includes("pi then gets no shared rules and none of its own.");
    expect(warned()).toBe(false);
    field("text").set_value("  ");
    expect(warned()).toBe(true);
    const dialog = all({ drawn: named("FormModal", view.dialog)[0] });
    expect(dialog.findIndex((one) => one.args[0] === "pi then gets no shared rules and none of its own.")).toBeLessThan(dialog.findIndex((one) => one.component === "CodeEditor"));
    await fill({ text: "" });
    await press("instructions-agy-edit");
    await fill({ text: "Agy." });
    await press("instructions-global-edit");
    await fill({ text: "Be kinder." });
    expect(changes()).toEqual([save({ kind: "harness", harness: "pi" }, { text: "", mode: "replace", hash: H("2") }), save({ kind: "harness", harness: "antigravity" }, { text: "Agy." }), save({ kind: "everyone" }, { text: "Be kinder.", hash: H("1") })]);
    expect(view.undoable).toBe(true);
  });

  test("a draft outlives a refusal, a lost link and somebody else's edit, over which it is saved only by a second press", async () => {
    await open("instructions");
    await press("instructions-global-edit");
    core.on("library.instructions_set", () => refuse("stale", "Whatever this says"));
    core.on("library.instructions", () => LATER);
    files[0] = { ...files[0], text: "Theirs.", hash: H("9") };
    await fill({ text: "Mine." });
    expect([view.dialog.is_open(), last(named("FormModal", view.dialog)[0], "submit_disabled")]).toEqual([true, true]);
    core.finish(core.running("library.instructions"), refuse("busy", "Disk busy"));
    await settle();
    expect([view.problem, last(named("FormModal", view.dialog)[0], "submit_disabled")]).toEqual(["Disk busy", false]);
    core.on("library.instructions", () => ({ files, native: [] }));
    await fill({});
    expect([view.dialog.is_open(), field("text").value(), texts().includes("It was changed meanwhile. Saving replaces what is there now: “Theirs.”")]).toEqual([true, "Mine.", true]);
    core.on("library.instructions_set", () => refuse("busy", "Not now"));
    await fill({});
    expect([view.problem, field("text").value()]).toEqual(["Not now", "Mine."]);
    setUi({ core: { state: "reconnecting" } });
    await settle();
    await fill({});
    expect([field("text").value(), last(named("FormModal", view.dialog)[0], "submit_disabled")]).toEqual(["Mine.", true]);
    setUi({ core: { state: "connected" } });
    core.on("library.instructions_set", () => LATER);
    await fill({});
    field("text").set_value("Mine, and more."); // while it is saved
    core.finish(core.running("library.instructions_set"), { path: "/d/x.md", bytes: 5, hash: H("a") });
    await settle();
    expect([view.dialog.is_open(), field("text").value()]).toEqual([true, "Mine, and more."]);
    core.on("library.instructions_set", () => ({ path: "/d/x.md", bytes: 15, hash: H("b"), ...change() }));
    await fill({});
    expect(changes().map(({ hash, text }) => [hash[0], text])).toEqual([["1", "Mine."], ["1", "Mine."], ["9", "Mine."], ["9", "Mine."], ["a", "Mine, and more."]]);
  });

  test("what an agent gets is read, and written and taken back when asked", async () => {
    await open("instructions");
    await press("instructions-agy-plan");
    const about = { harness: "antigravity" };
    for (const text of ["Antigravity in One reads, in this order:", "2. The agent's own file · /n/CLAUDE.md · read by the agent itself: It is its own", "Both name a style", "Be kind.", "The shared text changed"]) expect(texts()).toContain(text);
    expect(pills()).toContain("Changed since written");
    await press("instructions-agy-write");
    expect([toasts, pills().includes("Written")]).toEqual([[["Written", "success"]], true]);
    core.on("library.instruction_apply", () => ({ plans: [{ ...PLAN, ...about, failed: "read-only disk" }] }) as InstructionPlanReply);
    await press("instructions-agy-write");
    core.on("library.instruction_apply", () => ({ plans: [] }));
    await press("instructions-agy-write");
    await press("instructions-agy-plan");
    core.on("ledger.undo", () => ({ undone: [], skipped: ["chg_77"] }));
    await press("instructions-agy-undo");
    expect(toasts.slice(1)).toEqual([["read-only disk", "danger"], ["The file could not be written", "danger"], ["Nothing was undone: it was changed again since.", "warning"]]);
    const [plan, write] = [{ type: "library.instruction_plan", ...about, project: "prj_1" }, { type: "library.instruction_apply", which: about, place: { project: "prj_1" } }];
    expect(changes()).toEqual([plan, write, write, write, plan, { type: "ledger.undo", what: { kind: "change", change: "chg_77" } }, plan]);
    await press("instructions-agy-hide");
    expect(ids()).not.toContain("instructions-agy-write");
    await onScreen(undefined); // Chats are in no project
    sent.length = 0;
    await press("instructions-pi-plan");
    await press("instructions-pi-write");
    expect(changes()).toEqual([{ type: "library.instruction_plan", harness: "pi" }, { type: "library.instruction_apply", which: { harness: "pi" }, place: { default: true } }]);
  });

  test("the last plan that was asked for is shown, and none that was hidden, closed or is another project's", async () => {
    await open("instructions");
    core.on("library.instruction_plan", () => LATER);
    await press("instructions-pi-plan");
    await press("instructions-claude-plan");
    const [first, second] = core.runningAll("library.instruction_plan");
    core.finish(second, { plans: [PLAN] } as InstructionPlanReply);
    core.finish(first, { plans: [{ ...PLAN, harness: "pi" }] } as InstructionPlanReply);
    await settle();
    expect(view.planned.harness).toBe("claude");
    const stale = ["instructions-claude-write", "instructions-native-0-global"].map((id) => last(one(id), "on_click"));
    for (const leave of [() => press("instructions-claude-hide"), () => onScreen("prj_2"), escape]) {
      await press("instructions-pi-plan");
      await leave();
      core.finish(core.running("library.instruction_plan"), { plans: [{ ...PLAN, harness: "pi" }] } as InstructionPlanReply);
      await settle();
      expect(view.planned).toBeNull();
      if (leave !== escape) (await onScreen("prj_1"), await press("instructions-claude-plan"), core.finish(core.running("library.instruction_plan"), { plans: [PLAN] } as InstructionPlanReply), await settle());
    }
    // nor is anything written or copied from it once another project is on screen (before click, during preview, or on submit)
    await open("instructions");
    await onScreen("prj_2");
    view.planned = null;
    for (const click of stale) click({}, cx);
    await settle();
    expect([changes(), toasts]).toEqual([[], Array(2).fill(["Another project is on screen now: look at what its agents get first", "warning"])]);
    // in-flight adopt preview dropped if project switches before reply
    await onScreen("prj_1");
    core.on("library.instruction_plan", ({ harness }) => ({ plans: [{ ...PLAN, harness }] }) as InstructionPlanReply);
    await press("instructions-claude-plan");
    core.on("library.instructions_adopt", () => LATER);
    await press("instructions-native-0-global");
    await onScreen("prj_2");
    core.finish(core.running("library.instructions_adopt"), { items: [FOUND], digest: H("e"), done: false } as AdoptReply);
    await settle();
    expect(view.dialog.is_open()).toBe(false);
    // open adopt modal refuses to send if project switches before submit
    await onScreen("prj_1");
    await press("instructions-claude-plan");
    core.on("library.instructions_adopt", ({ digest }) => ({ items: [FOUND], digest: H("e"), done: Boolean(digest) }) as AdoptReply);
    await press("instructions-native-0-global");
    expect(view.dialog.is_open()).toBe(true);
    sent.length = 0;
    await onScreen("prj_2");
    await fill({ original: "keep" });
    expect(changes()).toEqual([]);
  });

  test("an agent's own file is copied in as it was read, over what is there only when that was said, and can come back", async () => {
    await open("instructions");
    await press("instructions-claude-plan");
    sent.length = 0;
    await press("instructions-native-0-global");
    expect(view.form.description).toContain("This replaces what is there now");
    await fill({ original: "keep" });
    const adopt = (harness: object, more: object = {}) => ({ type: "library.instructions_adopt", source: "/n/CLAUDE.md", harness, ...more });
    await press("instructions-native-0-own");
    expect(view.form.description).not.toContain("replaces");
    await fill({ mode: "replace" });
    const [everyone, claude] = [{ kind: "everyone" }, { kind: "harness", harness: "claude" }];
    expect(changes().filter(({ type }) => type === "library.instructions_adopt")).toEqual([adopt(everyone), adopt(everyone, { digest: H("e"), archive_source: false, links_too: false }), adopt(claude), adopt(claude, { mode: "replace", digest: H("e"), archive_source: true, links_too: true })]);
    expect(changes().at(-1).type).toBe("library.instruction_plan"); // read again
    core.on("library.instructions_adopt", () => ({ items: [{ ...FOUND, skipped: "It is a link" }], digest: H("e"), done: false }) as AdoptReply);
    await press("instructions-native-0-own");
    expect([view.dialog.is_open(), toasts]).toEqual([false, [["It is a link", "warning"]]]);
    // the originals: a skill's isn't here, nor one that is back already
    expect(ids().filter((id) => /^instructions-backup-\d$/.test(id))).toEqual(["instructions-backup-0"]);
    sent.length = 0;
    await press("instructions-backup-0-restore");
    await press("instructions-backup-0-purge");
    expect(changes()).toEqual([{ type: "library.adoption_restore", backup: "adopt_1" }]);
    await sure();
    expect(changes().at(-1)).toEqual({ type: "library.adoption_purge", backup: "adopt_1" });
  });

  test("a project's files are opened or made; those of one that is not on screen may not be there", async () => {
    show({ docs: { doc_1: { doc: "doc_1", path: "/code/one/AGENTS.md", rev: 3, saved: 2, disk: "same", line_end: "lf", readonly: false, tabs: [], recovery: "kept" } } });
    await open("instructions");
    expect(pills()).toContain("Unsaved");
    await press("project-file-1-open");
    expect([changes(), view.shell.is_open()]).toEqual([[{ type: "file.create", path: "/code/one/CLAUDE.md" }, { type: "file.open", path: "/code/one/CLAUDE.md" }], false]);
    await open("project");
    await go("Two");
    core.on("file.open", () => refuse("not_found"));
    await press("project-file-AGENTS.md-open");
    expect(view.form.title).toBe("Create AGENTS.md?");
    await fill({});
    expect(changes()[1]).toEqual({ type: "file.create", path: "/code/two/AGENTS.md" });
  });
});

describe("the project setups", () => {
  test("one is saved with the project's own choices, and edited without losing its own; saving changes no project", async () => {
    tools[1].at!.prj_1 = { on: false, why: "template" };
    await setups("prj_1");
    await press("setup-save");
    await fill({ name: "Mine", harness: "agy" });
    await press("setup-0-change");
    expect([field("harness").value(), view.form.description.includes("keep what they have until you sync")]).toEqual(["agy", true]);
    await fill({ name: "Reviewer 2" });
    expect(changes()).toEqual([
      { type: "library.template_save", name: "Mine", harness: "antigravity", choices: [{ tool: "skill:review", set: "off" }, { tool: "extension:model-rules", set: "on" }], created_from: "prj_1" },
      { type: "library.template_save", template: "tpl_1", name: "Reviewer 2", harness: "antigravity", model: "opus", choices: CHOICES },
    ]);
  });

  test("none is saved from the choices of the project that was shown before, or from ones that are not known", async () => {
    await setups("prj_1");
    expect(off("setup-save")).toBe(false);
    core.on("library.tools", () => LATER);
    view.scope.set_value("prj_2");
    view.turn(cx, {});
    await settle();
    expect([off("setup-save"), named("SettingRow", "setup-new")[0].args[1]]).toEqual([true, "Save Two's setup"]);
    core.finish(core.running("library.tools"), refuse("busy", "Unreadable"));
    await settle();
    expect([off("setup-save"), texts().includes("Unreadable")]).toEqual([true, true]);
    await setups("0");
    expect([off("setup-save"), ids().filter((id) => /^setup-\d-(apply|unlink)$/.test(id))]).toEqual([true, []]);
  });

  test("it says what it would do, then is used, live or pinned; not when it was changed since", async () => {
    await setups("prj_1");
    await press("setup-0-apply");
    expect(view.form.description).toBe("1 of 2 choices apply · extension:x: Blocked (policy)");
    show({ tools: { templates: [{ ...SETUPS[0], rev: 4 }, SETUPS[1]] } });
    await settle();
    expect(view.missing()).toStartWith("This setup was changed since");
    show({ tools: { templates: SETUPS } });
    await settle();
    await fill({ mode: "pinned" });
    const about = { type: "library.template_apply", template: "tpl_1", place: { project: "prj_1" } };
    expect(changes()).toEqual([{ ...about, pinned: false, preview: true }, { ...about, pinned: true }]);
  });

  test("it is synced to who follows it by a command of its own, and a project is unlinked from it", async () => {
    await setups("prj_2");
    expect([pills(), off("setup-1-apply"), last(named("SettingRow", "setup-0-live")[0], "description")]).toEqual([["Sync pending"], true, "Two · 1 without its last edit"]); // it follows another
    await press("setup-0-sync");
    expect(toasts).toEqual([["Synced, but for 1 choice: each project says which", "warning"]]);
    await press("setup-0-unlink");
    expect(toasts.at(-1)).toEqual(["Unlinked: the choices stay, as the project's own"]);
    expect(changes()).toEqual([{ type: "library.template_sync", template: "tpl_1" }, { type: "library.template_unlink", place: { project: "prj_2" } }]);
    show({ tools: { links: [{ ...LINK, pinned_rev: 2 }] } });
    await settle();
    expect([pills(), ids().includes("setup-0-live")]).toEqual([["Pinned"], false]); // a pinned one waits for nothing
  });

  test("a draft outlives a refusal and an edit of somebody else's, and keeps the choices that it has by then", async () => {
    await setups("prj_1");
    await press("setup-0-change");
    core.on("library.template_save", () => refuse("busy", "Not now"));
    await fill({ name: "Mine" });
    expect([view.problem, field("name").value()]).toEqual(["Not now", "Mine"]);
    show({ tools: { templates: [{ ...SETUPS[0], rev: 4, choices: [CHOICES[0]] }] } });
    await settle();
    expect(texts()).toContain("It was changed meanwhile: saving replaces its name, agent and model.");
    await fill({});
    expect(changes().at(-1).choices).toEqual([CHOICES[0]]);
    show({ tools: { templates: [] } });
    await settle();
    expect([view.missing(), field("name").value()]).toEqual(["This setup is gone.", "Mine"]);
  });
});

// ---- all of the pages ----

const SCENES: [string, () => Promise<unknown>][] = [
  ...["Skills", "Subagents", "Prompts", "Extensions", "MCP servers", "Plugins"].map((name): [string, () => Promise<unknown>] => [`library: ${name}`, async () => (await open("library"), await go(name))]),
  ["library: about", async () => (await open("library"), await go("Subagents"), await go("worker"), await press("tool-more"))],
  ["library: about a skill", async () => (await review(), await press("tool-more"))],
  ["library: Defaults", async () => (await open("library"), await choose("library-by", "By project"))],
  ["library: Chats", async () => (await open("library"), await choose("library-by", "By project"), await go("Chats"))],
  ["project_tools", async () => (await open("project_tools"), await choose("place-kinds", "Skills"), view.unfold("tool-0", cx))],
  ["instructions", async () => (await open("instructions"), await press("instructions-claude-plan"))],
  ["setups", () => setups("prj_1")], ["setups: Two", () => setups("prj_2")],
];
const HANDLERS: Record<string, (one: Drawn) => unknown[]> = { on_click: () => [{}, cx], on_change: () => [true, cx], on_select: (one) => [((last(one, "index") ?? 0) + 1) % one.args[1].length, cx] };
const LOCAL = /^(library-by|place-kinds|page-|tool-more|tool-limit|tool-open|project-tools|skill-edit|profile-\d-edit|settings-|mcp_server-0-remove|instructions-claude-hide)/;

describe("the pages", () => {
  test("before anything was read each says so, and offers nothing that changes something", async () => {
    await begin(NOTHING);
    for (const type of ["library.tools", "library.instructions", "library.adoptions"] as const) core.on(type, () => LATER);
    for (const page of ["library", "project_tools", "instructions", "tools/Project setups"]) {
      await open(page);
      const said = JSON.stringify([texts(), named("EmptyState").flatMap((it) => [it.args[0], last(it, "description")])]);
      expect([page, /Not read yet|Reading them/.test(said), /None is saved|No skills|None has its own|"None\."/.test(said)]).toEqual([page, true, false]);
      const live = draw().filter((it) => ["Button", "Switch"].includes(it.component) && !last(it, "disabled")).map(({ args }) => args[0]);
      expect([page, live.filter((id) => !LOCAL.test(id))]).toEqual([page, []]);
      await escape();
    }
  });

  test("empty, refused and unreadable are each said as what they are", async () => {
    tools = [];
    await begin({ library: { ...LIBRARY, native: [] }, tools: { ...TOOLS_VIEW, templates: [], links: [] } });
    tools = [];
    await open("library");
    expect([named("EmptyState")[0].args[0], labels().includes("Skills")]).toEqual(["No skills", true]);
    await go("Plugins");
    expect(named("EmptyState")[0].args[0]).toBe("No plugins");
    show({ library: { ...LIBRARY, native: [], refreshing: true } });
    await settle();
    expect(last(named("EmptyState")[0], "description")).toBe("Reading them…");
    await setups("prj_1");
    expect(texts()).toContain("None is saved yet.");
    show({ tools: { templates_problem: "The file is torn" } });
    await settle();
    expect([texts().includes("None is saved yet."), texts().includes("The file is torn")]).toEqual([false, true]);
    for (const type of ["library.tools", "library.instructions", "library.adoptions"] as const) core.on(type, () => refuse("busy", `No ${type}`));
    await open("instructions");
    expect([texts().includes("No library.instructions"), texts().includes("No library.adoptions"), off("instructions-pi-edit"), texts().includes("None has its own")]).toEqual([true, true, true, false]);
    await open("project_tools");
    expect([texts().includes("No library.tools"), texts().includes("None.")]).toEqual([true, false]);
  });

  test("offline, and where the core does not allow it, all is shown and nothing can be changed; it is read again once there is a link", async () => {
    for (const [name, words] of [["offline", "Deckhand is not connected"], ["not allowed", "only at the Mac"]]) {
      for (const [scene, reach] of SCENES) {
        await begin();
        await reach();
        if (name === "offline") setUi({ core: { state: "reconnecting" } });
        else show({ actions: { can: [...LOOKS, "library.instruction_plan", "agent.profile.list"] } });
        await settle();
        const live = draw().filter((it) => ["Button", "IconButton", "Switch"].includes(it.component) && !last(it, "disabled")).map(({ args }) => args[0]);
        const opens = name === "offline" ? [] : live.filter((id) => id === "project-file-0-open" || id === "mcp_server-0-open" || /-plan$|-original$/.test(id));
        expect([name, scene, live.filter((id) => !LOCAL.test(id) && !opens.includes(id))]).toEqual([name, scene, []]);
        const expected = name === "not allowed" && scene === "setups" ? "Setups can be changed only at the Mac" : words;
        if (!/MCP|Plugins/.test(scene)) expect([name, scene, texts().some((text) => String(text).includes(expected))]).toEqual([name, scene, true]);
      }
    }
    await open("library");
    setUi({ core: { state: "reconnecting" } });
    sent.length = 0;
    setUi({ core: { state: "connected" } });
    await settle();
    expect(sent).toEqual([{ type: "library.tools", place: { default: true }, compare: true }]);
  });

  test("what is changed elsewhere is read again", async () => {
    await review();
    activate([{ tool: "skill:review", set: "off", place: { project: "prj_1" } } as PlacedChoice]);
    change();
    await settle();
    expect([on("place-prj_1-on"), view.undoable]).toEqual([false, false]);
  });

  test("all that is found is there to be marked", async () => {
    for (const views of [{}, NOTHING]) {
      await begin(views);
      await open("instructions");
      const found = index().filter(({ id, place }: { id: string; place: string }) => id && ["library", "instructions", "tools.5"].includes(place));
      expect(found.map(({ id }: { id: string }) => id)).toEqual(["instructions-global", "instructions-own", "instructions-project", "instructions-order", "tools-policy", "setup-new"]);
      for (const it of found) {
        view.go(cx, it);
        await settle();
        expect([it.id, named("Row").filter((row) => last(row, "label") === "The setting you looked for").length]).toEqual([it.id, 1]);
      }
    }
  });

  test("ids are said once, a state is drawn in one place, and every icon is there", async () => {
    const ICONS = new Set([...readFileSync(`${ROOT}tests/library-icons.txt`, "utf8").split("\n"), ...readdirSync(`${ROOT}assets/icons`).map((name) => name.replace(".svg", ""))]);
    for (const [scene, reach] of SCENES) {
      await begin();
      await reach();
      const [said, drawn] = [ids(), draw()];
      const states = drawn.flatMap((it) => [it.args, ...it.calls.map((call) => call.args)].flat()).filter((given) => STATES.includes(given?.kind));
      expect([scene, said.filter((id, i) => said.indexOf(id) !== i), states.filter((it, i) => states.indexOf(it) !== i).length]).toEqual([scene, [], 0]);
      const icons = drawn.flatMap((it) => (it.component === "Icon" ? [it.args[0]] : it.component === "IconButton" ? [it.args[1]] : it.calls.filter(({ name }) => name === "icon").map(({ args }) => args[0])));
      expect([scene, icons.filter((icon) => !ICONS.has(icon))]).toEqual([scene, []]);
    }
  });

  test.each([
    ["library", ["agent.extension", "agent.profile.set", "file.open", "library.tool_activate", "library.tool_policy"]],
    ["instructions", ["file.create", "file.open", "ledger.undo", "library.adoption_purge", "library.adoption_restore", "library.instruction_apply", "library.instruction_plan", "library.instructions_adopt", "library.instructions_set"]],
    ["setups", ["library.template_apply", "library.template_save", "library.template_sync", "library.template_unlink"]],
  ])("whatever is pressed in the %s is a command that the core takes", async (page, commands) => {
    const [types, pressed] = [new Set<string>(), new Set<string>()]; // (what is on several scenes is pressed once)
    const handlers = () => {
      const drawn = draw(), rail = new Set(drawn.find(({ component }) => component === "ListDetailShell")!.calls.filter(({ name }) => name === "row").flatMap(({ args }) => all(args[0])));
      return drawn.filter((it) => !rail.has(it) && !last(it, "disabled")).flatMap((it) => it.calls.filter(({ name }) => HANDLERS[name]).map(({ name, args }) => ({ key: `${it.component} ${typeof it.args[0] === "string" ? it.args[0] : last(it, "label")} ${name}`, does: () => args[0](...HANDLERS[name](it)) })));
    };
    for (const [scene, reach] of SCENES.filter(([scene]) => scene.startsWith(page) || (page === "library" && scene === "project_tools"))) {
      await begin();
      await reach();
      for (const [i, { key: what }] of handlers().entries()) {
        const key = what.includes("default-on") ? `${scene} ${what}` : what; // (an extension's is a setting)
        if (pressed.has(key)) continue;
        pressed.add(key);
        await begin();
        await reach();
        core.on("agent.extension", () => ({}));
        expect(typeof handlers()[i].does()?.then).toBe("undefined"); // the runtime takes no promise from a callback
        await settle(); // (fails for a command that the protocol doesn't have)
        if (view.sure.is_open()) await sure();
        if (view.form) await fill(Object.fromEntries(view.form.fields.filter(({ state }: any) => !state.value()).map(({ key }: any) => [key, "x"])));
        for (const { type } of changes()) types.add(type);
      }
    }
    expect([...types].sort()).toEqual(commands);
  });

  test("review guards: template hidden projects, extension/file gating, remote label, returning project & locked setup rows", async () => {
    const proj = (id: string, name: string, folder: string, more: object = {}) => ({ project: id, name, folder, repository: true, temporary: false, mark: "quiet", unseen: false, missing: false, hidden: false, ...more });
    // 1. Hidden project with only why="template" is NOT aside and is included in Off everywhere
    await begin();
    places = ["prj_1", "prj_2", "prj_4"];
    show({ projects: { prj_4: proj("prj_4", "Hidden", "/code/h", { hidden: true }) } });
    Object.assign(tools[1], { at: { chats: { on: false, why: "project" }, prj_1: { on: true, why: "global" }, prj_2: { on: true, why: "global" }, prj_4: { on: true, why: "template" } } });
    await review();
    await press("everywhere-off");
    expect(changes().at(-1)).toEqual({ type: "library.tool_activate", choices: [{ tool: "skill:review", set: "off", place: { default: true } }, { tool: "skill:review", set: "off", place: { project: "prj_4" } }] });

    // 2. agent.extension and file.create are gated independently of library.tool_activate
    await begin();
    show({ actions: { can: [...LOOKS, "library.tool_activate"] } });
    await open("library");
    await go("Extensions");
    expect([off("default-on"), off("place-prj_1-on")]).toEqual([true, false]);
    await open("instructions");
    expect([off("project-file-0-open"), off("project-file-1-open")]).toEqual([false, true]);

    // 3. Remote project on screen does not label global defaults with remote project's name
    await begin();
    show({ projects: { "prj_3@00000000000000a2": proj("prj_3@00000000000000a2", "Far", "/far") } });
    await open("instructions");
    await onScreen("prj_3@00000000000000a2");
    await press("instructions-claude-plan");
    expect([texts().includes("Claude Code reads, in this order:"), texts().some((t) => String(t).includes("in Far"))]).toEqual([true, false]);

    // 4. Missing project returning on library refreshes library.tools, and external change refreshes tools/Project setups
    await begin();
    show({ projects: { prj_5: proj("prj_5", "Away", "/away", { missing: true }) } });
    await open("library");
    sent.length = 0;
    places = ["prj_1", "prj_2", "prj_5"];
    show({ projects: { prj_5: proj("prj_5", "Away", "/away", { missing: false }) } });
    await settle();
    expect(sent.some((c) => c.type === "library.tools")).toBe(true);
    await setups("prj_1");
    sent.length = 0;
    change();
    await settle();
    expect(sent.some((c) => c.type === "library.tools")).toBe(true);

    // 5. Locked/restricted tool with here !== "inherit" is excluded when saving a project setup
    await begin();
    Object.assign(tools[0], { at: { prj_1: { on: true, why: "lock" } }, more: { here: "off" } });
    Object.assign(tools[1], { at: { prj_1: { on: true, why: "project" } } });
    await setups("prj_1");
    await press("setup-save");
    await fill({ name: "Clean" });
    expect(changes().at(-1)).toMatchObject({ type: "library.template_save", choices: [{ tool: "skill:review", set: "on" }, { tool: "extension:model-rules", set: "on" }] });
  });
});
