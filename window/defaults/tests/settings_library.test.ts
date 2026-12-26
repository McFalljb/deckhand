// Settings: the library, the instructions and the setups. (What draws them: settings.ts.)
import { beforeEach, describe, expect, test } from "bun:test";
import { all, last, load, made } from "./load";
import { at, begin, card, changes, CHATS, choose, chosen, copied, CORE, cx, does, draw, escape, failed, field, fill, flip, focus, harness, hold, ids, KINDS, named, now, onScreen, open, press, read, replies, REPLIES, rig, save, scope, sent, Settings, settings, settle, setUi, shell, start, state, TABS, toasts, tool, TWO, update, view } from "./settings";
beforeEach(begin);

describe("what is changed", () => {
  test("replacing the shared instructions with nothing is warned about", async () => {
    await open("instructions");
    await press("instructions-pi-edit");
    field("mode").set_value("replace");
    const warned = () => named("Text", "pi then gets no shared rules and none of its own.").length;
    expect(warned()).toBe(0);
    field("text").set_value("  ");
    expect(warned()).toBe(1);
    await fill({ text: "" });
    expect(changes().at(-1)).toEqual({ type: "instructions_set", target: "pi", mode: "replace", text: "", expected_hash: "p" });
    // and what was last written can be taken back, for as long as its project is there
    await press("instructions-claude-plan");
    rig.sent = [];
    await press("instructions-claude-undo");
    expect(changes()[0]).toEqual({ type: "ledger_undo", change_id: 77 });
  });

  test("the tools are found by name, agent and state", async () => {
    await open("tools");
    const shown = () => named("SettingRow").map(({ args }) => args[0]).filter((id) => /^skill-\d$/.test(id));
    const cut = (state: string, harness = "", words = "") => (view.filters.state.set_value(state), view.filters.harness.set_value(harness), view.finder.set_value(words), shown());
    expect(cut("all")).toEqual(["skill-0", "skill-1", "skill-2", "skill-3"]);
    expect(cut("all", "", "/s/draft")).toEqual(["skill-1"]);
    expect(cut("archived")).toEqual(["skill-2"]);
    expect(cut("review")).toEqual(["skill-0"]);
    expect(cut("all", "codex")).not.toContain("skill-3"); // Claude Code's own
    expect(cut("local")).toEqual([]);
    expect(named("Text", "None that the filters leave.").length).toBeGreaterThan(0);
    await press("tools-clear");
    expect(shown()).toHaveLength(4);
  });

  const FROM = "/n/CLAUDE.md";
  const setupsOf = async (project: string) => {
    await open("tools");
    await scope(project);
    view.set(cx, { tab: TABS.tools.indexOf("Project setups") });
    await settle();
    rig.sent = [];
  };

  test("a project's setup is saved with its own choices, and edited without losing them", async () => {
    replies.catalog_list = { ...REPLIES.catalog_list, tools: [tool("skill:review", "skills", "workspace"), tool("skill:draft", "skills"), { ...tool("extension:x", "extensions", "template"), resolution: { ...tool("extension:x", "extensions", "template").resolution, on: false } }] };
    await setupsOf("1");
    await press("setup-save");
    await fill({ name: "Mine", harness: "codex" });
    await press("setup-0-change");
    await fill({ name: "Reviewer 2" });
    const selections = ["skill:review=on", "extension:x=off"];
    expect(changes()).toEqual([
      { type: "setup_template_save", name: "Mine", harness: "codex", selections },
      { type: "setup_template_save", id: "t1", name: "Reviewer 2", harness: "claude", model: "opus", selections },
    ]);
  });

  test("a setup is not saved from the choices of the project that was shown before", async () => {
    const disabled = () => last(named("Button", "setup-save")[0], "disabled");
    const own = (id: string) => ({ ...REPLIES.catalog_list, tools: [tool(id, "skills", "workspace")] });
    replies.catalog_list = own("skill:one");
    await setupsOf("1");
    expect(disabled()).toBe(false);
    const [late, again] = [hold("catalog_list"), hold("catalog_list")];
    await scope("2");
    expect([disabled(), named("SettingRow", "setup-new")[0].args[1]]).toEqual([true, "Save Two's setup"]);
    await scope("1");
    await scope("2");
    await late(own("skill:late")); // of the first time: another was asked for since
    await again(own("skill:one"));
    expect(disabled()).toBe(false); // the third answer came at once
    const refused = hold("catalog_list");
    await scope("1");
    expect(disabled()).toBe(true);
    await refused({ ok: false, error: "Unreadable" });
    expect(disabled()).toBe(true);
    replies.catalog_list = own("skill:two");
    await scope("2");
    await press("setup-save");
    await fill({ name: "Second" });
    expect(changes()).toEqual([{ type: "setup_template_save", name: "Second", harness: "pi", selections: ["skill:two=on"] }]);
  });

  test("when the project of the tools goes, the library's are read", async () => {
    await open("tools");
    await scope("2");
    rig.sent = [];
    update({ workspaces: { ...CORE.workspaces, items: CORE.workspaces.items.slice(0, 1) } });
    await settle();
    expect(sent).toContainEqual({ type: "catalog_list", project_id: 0 });
    expect(view.catalog.tools).toHaveLength(REPLIES.catalog_list.tools.length);
  });

  test("a setup says what it would do, then is used, live or pinned", async () => {
    await setupsOf("1");
    await press("setup-0-apply");
    expect(view.form.description).toContain("1 of 2 choices apply");
    expect(view.form.description).toContain("extension:x: Blocked (policy)");
    await fill({ mode: "pinned" });
    const about = { type: "setup_template_apply", template_id: "t1", project_id: 1 };
    expect(changes()).toEqual([{ ...about, preview: true }, { ...about, mode: "pinned" }]);
  });

  test("a setup is synced to who follows it, and a project unlinked from it", async () => {
    await setupsOf("2");
    expect(named("StatusPill").map((one) => one.args[1])).toContain("Sync pending");
    expect(last(named("Button", "setup-1-apply")[0], "disabled")).toBe(true); // it follows another
    await press("setup-0-sync");
    await press("setup-0-unlink");
    expect(changes()).toEqual([{ type: "setup_template_sync", template_id: "t1" }, { type: "setup_template_unlink", project_id: 2 }]);
    await setupsOf("0"); // no project
    expect(last(named("Button", "setup-save")[0], "disabled")).toBe(true);
    expect(ids().filter((id) => /^setup-\d-(apply|unlink)$/.test(id))).toEqual([]);
  });

  test("what an agent gets is read, and written when asked", async () => {
    await open("instructions");
    await press("instructions-claude-plan");
    for (const text of ["Claude Code in One reads, in this order:", "Both name a style", "Be kind."]) expect([text, named("Text", text).length]).toEqual([text, 1]);
    replies.instruction_plan = { ...REPLIES.instruction_plan, targets: [{ status: "failed", error: "read-only disk" }] };
    await press("instructions-claude-write");
    expect(toasts).toEqual([["read-only disk", "danger"]]);
    const about = { type: "instruction_plan", project_id: 1, harness: "claude" };
    expect(changes()).toEqual([about, { ...about, apply: true }]);
    await press("instructions-claude-hide");
    expect(ids()).not.toContain("instructions-claude-write");
  });

  test("an agent's own file is copied in as it was read, for all or for that agent", async () => {
    await open("instructions");
    await press("instructions-claude-plan");
    rig.sent = [];
    await press("instructions-native-0-global");
    expect(view.form.description).toContain("This replaces what is there now");
    await fill({ original: "keep" });
    const kept = { type: "instructions_adopt", source_path: FROM, target: "global" };
    expect(changes().filter(({ type }) => type === "instructions_adopt")).toEqual([kept, { ...kept, expected_digest: "nd", archive_source: false, cleanup_symlinks: false }]);
    rig.sent = [];
    await press("instructions-native-0-own");
    await fill({ mode: "replace" });
    const own = { ...kept, target: "claude" };
    expect(changes().filter(({ type }) => type === "instructions_adopt")).toEqual([own, { ...own, mode: "replace", expected_digest: "nd", archive_source: true, cleanup_symlinks: true }]);
    expect(changes().at(-1).type).toBe("instruction_plan"); // read again
  });

  test("what an agent gets is of the project on screen, not of the one the sidebar has selected", async () => {
    update({ workspaces: { ...CORE.workspaces, selected: 2 } });
    await open("instructions");
    await press("instructions-claude-plan");
    await press("instructions-claude-write");
    const about = { type: "instruction_plan", project_id: 1, harness: "claude" };
    expect(changes()).toEqual([about, { ...about, apply: true }]);
    update({ workspaces: { ...CORE.workspaces, selected: 1 } });
    expect(ids()).toContain("instructions-claude-write"); // the sidebar has no say in it
    onScreen(null);
    rig.sent = [];
    await press("instructions-claude-plan");
    expect(changes()).toEqual([{ ...about, project_id: 0 }]);
    expect(named("Text", "Claude Code reads, in this order:")).toHaveLength(1);
  });

  test("a plan goes with its project, and nothing is written or copied in from it after that", async () => {
    await open("instructions");
    await press("instructions-claude-plan");
    const click = (id: string) => last(named("Button", id)[0], "on_click");
    const stale = ["write", "native-0-global"].map((id) => click(id === "write" ? "instructions-claude-write" : `instructions-${id}`));
    rig.sent = [];
    onScreen(TWO);
    expect([view.planned, ids().filter((id) => /^instructions-(claude-write|native)/.test(id))]).toEqual([null, []]);
    for (const press of stale) press({}, cx);
    await settle();
    expect([changes(), toasts.length]).toEqual([[], 2]);
    onScreen(CORE.tools.project);
    expect(view.planned).toBeNull(); // nor does it come back
    // one that is still being read is of the project that was left
    const late = hold("instruction_plan");
    await press("instructions-claude-plan");
    onScreen(TWO);
    await late(REPLIES.instruction_plan);
    expect(view.planned).toBeNull();
  });

  test("a file is not copied in once another project is on screen", async () => {
    await open("instructions");
    await press("instructions-claude-plan");
    const late = hold("instructions_adopt");
    await press("instructions-native-0-own");
    onScreen(TWO);
    await late(REPLIES.instructions_adopt);
    expect(view.form).toBeNull();
    onScreen(CORE.tools.project);
    await press("instructions-claude-plan");
    await press("instructions-native-0-own");
    onScreen(TWO);
    rig.sent = [];
    await fill({ mode: "replace" });
    expect([changes(), view.dialog.is_open(), toasts.length]).toEqual([[], false, 2]);
  });
});

describe("who has what", () => {
  const sentTo = () => changes().flatMap(({ type, changes, name, on }) => (type === "catalog_set_activations" ? [changes] : [[type, name, on]]));
  const words = () => draw().filter(({ component }) => component === "Text").map(({ args }) => args[0]);
  /** The rows of the list on the left, by what a screen reader has for them; `go` presses one. */
  const list = () => named("ListDetailShell")[0].calls.filter(({ name }) => name === "row").flatMap(({ args }) => all(args[0])).filter((one) => one.component === "Row" && last(one, "on_click"));
  const labels = () => list().map((one) => last(one, "label"));
  const go = async (label: string) => {
    const row = list().find((one) => last(one, "label") === label);
    if (!row) throw new Error(`${label} is not in ${labels()}`);
    last(row, "on_click")({}, cx);
    await settle();
  };
  const on = (id: string) => last(named("Switch", id)[0], "checked");
  const tools = (press = "project_tools") => (setUi({ settings_open: true, settings_page: press }), settle());
  const off = (id: string, kind: string, source = "global") => ({ ...tool(id, kind, source), resolution: { ...tool(id, kind, source).resolution, on: false } });

  test("a tool has every place beside it, each with a switch of its own", async () => {
    await open("library");
    await go("skill:review, on in 2 of 3");
    expect(named("Switch").map(({ args }) => args[0])).toEqual(["default-on", `place-${CHATS}-on`, "place-1-on", "place-2-on"]);
    expect([on("default-on"), on(`place-${CHATS}-on`), on("place-1-on")]).toEqual([true, false, true]);
    expect(ids().filter((id) => /^place-.*-inherit$/.test(id))).toEqual([`place-${CHATS}-inherit`]); // only what was set there has a way back
    expect(named("StatusPill", "accent").map(({ args }) => args[1])).toEqual(["Set here"]);
    await flip("default-on", false);
    await flip("place-2-on", false); // neither is on screen
    await flip(`place-${CHATS}-on`, true);
    await press(`place-${CHATS}-inherit`);
    expect(sentTo()).toEqual([["0/skill:review=off"], ["2/skill:review=off"], [`${CHATS}/skill:review=on`], [`${CHATS}/skill:review=inherit`]]);
  });

  test("all of the places at once: only what differs is sent, in one change", async () => {
    await open("library");
    await go("skill:review, on in 2 of 3");
    await press("everywhere-on");
    await press("everywhere-off");
    await press("everywhere-inherit");
    expect(sentTo()).toEqual([[`${CHATS}/skill:review=on`], ["0/skill:review=off"], [`${CHATS}/skill:review=inherit`]]);
    // one that is locked has nothing to switch, and says so
    await go("skill:draft, on in 3 of 3");
    expect(named("Switch").every((one) => last(one, "disabled"))).toBe(true);
    expect([last(named("Button", "everywhere-off")[0], "disabled"), words().filter((text) => text === "Locked").length]).toEqual([true, 3]);
  });

  test("what an extension of Deckhand's is by default is its setting; where it is otherwise, the catalog's", async () => {
    replies.catalog_list = { ...REPLIES.catalog_list, tools: [tool("extension:model-rules", "extensions")], compare: { workspaces: ["", "/code/one"], tools: [{ id: "extension:model-rules", in: [{ on: false, source: "workspace" }] }] } };
    await open("library");
    await go("Extensions");
    await flip("default-on", false);
    await flip("place-1-on", true);
    await press("everywhere-on");
    expect(sentTo()).toEqual([["set_pi_extension", "model-rules", false], ["1/extension:model-rules=on"], ["1/extension:model-rules=on"]]);
  });

  test("one that is for some projects is read in each place the comparison has not, and no answer is another tool's", async () => {
    const limited = { ...off("skill:review", "skills", "restricted") };
    const plain = { ...REPLIES.catalog_list, tools: [limited, tool("skill:other", "skills")] };
    replies.catalog_list = { ...plain, compare: { workspaces: [""], tools: [] } };
    update({ settings: { ...settings, skills: [{ ...settings.skills[0], projects: ["/code/two"] }] } });
    const [library, chats, one, two] = [hold("catalog_list"), hold("catalog_list"), hold("catalog_list"), hold("catalog_list")];
    await open("library");
    view.chosen = "skill:review";
    await library(replies.catalog_list);
    rig.sent = [];
    expect([on("place-2-on"), last(named("Switch", "place-2-on")[0], "disabled")]).toEqual([false, true]); // not known yet
    await chats(plain);
    await one(plain);
    await two({ tools: [tool("skill:review", "skills")] });
    expect(sent).toEqual([{ type: "catalog_list", project_id: 1, kind: "skills" }, { type: "catalog_list", project_id: 2, kind: "skills" }]);
    expect([1, 2, CHATS].map((id) => [on(`place-${id}-on`), last(named("Switch", `place-${id}-on`)[0], "disabled")])).toEqual([[false, true], [true, false], [false, true]]);
    // what it is for is changed in its own file
    await press("tool-limit");
    expect(view.form.title).toBe("Who gets review");
    view.dialog.dismiss();
    await settle();
    // another is chosen while it is read again: nothing more is asked for, and what comes is not that one's
    const late = hold("catalog_list");
    view.apart = null;
    await go("skill:review, on in Some");
    rig.sent = [];
    await go("skill:other, on in 3 of 3");
    await late({ tools: [off("skill:review", "skills")] });
    expect([sent, on("place-2-on")]).toEqual([[], true]);
  });

  test("nothing is done to all places before each is known, and one the core refused to tell of is not known", async () => {
    // on in One and in two that no choice is set in, one of them hidden; the default is no answer for any
    update({ workspaces: { ...CORE.workspaces, items: [...CORE.workspaces.items, { id: 3, label: "Three", group: "projects", cwd: "/code/three", hidden: true }, { id: 4, label: "Four", group: "projects", cwd: "/code/four", hidden: true }] } });
    const here = (...tools: any[]) => ({ tools });
    replies.catalog_list = { ...REPLIES.catalog_list, tools: [off("skill:review", "skills", "restricted")], compare: { workspaces: ["", "/chats"], tools: [{ id: "skill:review", in: [{ on: false, source: "restricted" }] }] } };
    const bulk = () => ["everywhere-on", "everywhere-off"].map((id) => !last(named("Button", id)[0], "disabled"));
    const [library, ...reads] = Array.from({ length: 5 }, () => hold("catalog_list"));
    await open("library");
    await library(replies.catalog_list);
    const [four, one, three, two] = reads; // by their names
    await four(here(off("skill:review", "skills", "restricted")));
    await one(here(tool("skill:review", "skills")));
    expect([on("place-1-on"), bulk()]).toEqual([true, [false, false]]);
    await three(here(tool("skill:review", "skills")));
    await two({ ok: false, error: "busy" });
    expect([words().includes("On in 2 of 4 · 1 could not be read"), words().includes("Could not be read"), last(named("Switch", "place-2-on")[0], "disabled"), bulk()]).toEqual([true, true, true, [false, false]]);
    expect(ids().includes("place-4-on")).toBe(false); // hidden, and nothing to switch in it
    // asked again it is told, and all it is on in are switched
    const again = Array.from({ length: 4 }, () => hold("catalog_list"));
    await go("skill:review, on in Some");
    for (const [i, answer] of again.entries()) {
      expect(bulk()).toEqual([false, false]);
      await answer(here(i === 0 ? off("skill:review", "skills", "restricted") : tool("skill:review", "skills")));
    }
    expect([words().includes("On in 3 of 4"), bulk()]).toEqual([true, [false, true]]);
    const [look, ...looks] = Array.from({ length: 5 }, () => hold("catalog_list"));
    await press("everywhere-off");
    await look(replies.catalog_list);
    const stale = hold("catalog_list");
    for (const [i, answer] of looks.entries()) await answer(here(i === 0 ? off("skill:review", "skills", "restricted") : tool("skill:review", "skills")));
    expect(bulk()).toEqual([false, false]); // what it was before is not what it is
    await stale(replies.catalog_list);
    expect(sentTo()).toEqual([["1/skill:review=off", "3/skill:review=off", "2/skill:review=off"]]);
  });

  test("a project that comes while a tool is shown is asked about too", async () => {
    replies.catalog_list = { ...REPLIES.catalog_list, tools: [off("skill:review", "skills", "restricted")], compare: { workspaces: [""], tools: [] } };
    await open("library");
    rig.sent = [];
    update({ workspaces: { ...CORE.workspaces, items: [...CORE.workspaces.items, { id: 5, label: "Five", group: "projects", cwd: "/code/five" }] } });
    await settle();
    expect(sent.at(0)).toEqual({ type: "catalog_list", project_id: CHATS, kind: "skills" });
    expect([sent.some(({ project_id }) => project_id === 5), words().includes("Reading…")]).toEqual([true, false]);
  });

  // ---- all places at once: those that are named, and no other ----

  const bulk = (id: string) => named("Button", id)[0];
  const ready = () => ["everywhere-on", "everywhere-off"].map((id) => !last(bulk(id), "disabled"));
  /** The comparison of the core's, with a project that a template has the review on in. */
  const pinned = (name: string) => ({ ...REPLIES.catalog_list, tools: [tool("skill:review", "skills")], compare: { workspaces: ["", `/code/${name}`], tools: [{ id: "skill:review", in: [{ on: true, source: "template" }] }] } });
  const withProjects = (...more: any[]) => update({ workspaces: { ...CORE.workspaces, items: [...CORE.workspaces.items, ...more] } });

  test("opened again, nothing is done to all places before they were compared again", async () => {
    replies.catalog_list = pinned("two");
    await open("library");
    await escape();
    const reads = [hold("catalog_list"), hold("catalog_list")];
    await open("library");
    // the tools are still known from before, and where they are on is not
    expect([ready(), last(bulk("everywhere-off"), "tooltip"), on("place-2-on"), words().includes("Reading where it is on…")]).toEqual([[false, false], "Reading where it is on…", false, true]);
    for (const answer of reads) await answer(replies.catalog_list);
    expect(last(bulk("everywhere-off"), "tooltip")).toBeUndefined();
    await press("everywhere-off");
    expect(sentTo()).toEqual([["0/skill:review=off", "2/skill:review=off"]]);
  });

  test("a hidden project that comes while the others are read is read too, before anything is done to all", async () => {
    replies.catalog_list = { ...REPLIES.catalog_list, tools: [off("skill:review", "skills", "restricted")], compare: { workspaces: [""], tools: [] } };
    const reads = Array.from({ length: 4 }, () => hold("catalog_list"));
    await open("library");
    const there = { tools: [tool("skill:review", "skills")] };
    await reads[0](replies.catalog_list);
    await reads[1](there);
    withProjects({ id: 5, label: "Five", group: "projects", cwd: "/code/five", hidden: true });
    const fifth = Array.from({ length: 4 }, () => hold("catalog_list"));
    await reads[2](there);
    await reads[3](there);
    expect(ready()).toEqual([false, false]); // of the fifth nothing is known
    for (const answer of fifth) await answer(there);
    expect([ready(), sent.some(({ project_id }) => project_id === 5)]).toEqual([[false, true], true]);
    const again = Array.from({ length: 5 }, () => hold("catalog_list"));
    await press("everywhere-off");
    expect([sentTo(), ready()]).toEqual([[], [false, false]]); // they are looked at once more first
    await again[0](replies.catalog_list);
    for (const answer of again.slice(1)) await answer(there);
    expect(sentTo()).toEqual([[`${CHATS}/skill:review=off`, "5/skill:review=off", "1/skill:review=off", "2/skill:review=off"]]);
  });

  test("all places are looked at again right before: nothing is sent when they are not what was shown", async () => {
    replies.catalog_list = pinned("one");
    await open("library");
    replies.catalog_list = pinned("two"); // done elsewhere, and nobody told
    await press("everywhere-off");
    expect([sentTo(), toasts.map(([, tone]) => tone), words().includes("From its setup")]).toEqual([[], ["warning"], true]);
    await press("everywhere-off");
    expect(sentTo()).toEqual([["0/skill:review=off", "2/skill:review=off"]]);
    // none can be pressed while a switch is still being answered
    const answered = hold("catalog_set_activations");
    await flip("place-2-on", false);
    expect(ready()).toEqual([false, false]);
    await answered();
    // nor is anything sent when a switch is pressed after it, or it is closed before that
    const [flipped, look] = [hold("catalog_set_activations"), hold("catalog_list")];
    rig.toasts = [];
    await press("everywhere-off");
    await flip("place-1-on", false);
    await look(pinned("two"));
    expect([sentTo().slice(2), toasts.length]).toEqual([[["1/skill:review=off"]], 1]);
    await flipped();
    const late = hold("catalog_list");
    await press("everywhere-off");
    await escape();
    await late(pinned("two"));
    expect([sentTo().length, toasts.length]).toEqual([3, 2]);
  });

  // ---- Undo: of the last thing that was done, or of nothing ----

  const undoes = () => [...named("Button", "undo"), ...named("IconButton", "undo")].filter((one) => !last(one, "disabled")).length;
  /** The core made a change that it can take back. */
  const kept = (change_id: number) => ((replies.catalog_set_activations = { change_id }), update({ settings: { ...now.settings, undo: { change_id, area: "tools" } } }));

  test("Undo never takes back what is older than the last thing that was done", async () => {
    await open("library");
    await go("skill:review, on in 2 of 3");
    expect(undoes()).toBe(0); // the core has one of before: what was done after that, nobody knows here
    kept(42);
    await flip("place-2-on", false);
    expect(undoes()).toBe(1);
    // the default of one of Deckhand's extensions is in no history
    await go("Extensions");
    await go("GPT model rules, on in 3 of 3");
    const answer = hold("set_pi_extension");
    await flip("default-on", false);
    expect(undoes()).toBe(0); // nor while it is being done
    await answer({});
    expect([sentTo(), undoes()]).toEqual([[["2/skill:review=off"], ["set_pi_extension", "model-rules", false]], 0]);
    for (const page of ["appearance", "project"]) {
      view.show(page, cx);
      await settle();
      expect([page, undoes()]).toEqual([page, 0]);
    }
    view.set(cx, { page: "safety", tab: 3 });
    expect(last(named("Button", "undo-last-go")[0], "disabled")).toBe(true);
    await escape();
    await open("library");
    expect(undoes()).toBe(0);
    // what is done after it can be taken back, and is what is
    kept(43);
    await flip("place-2-on", false);
    await press("undo");
    expect([changes().at(-1), undoes()]).toEqual([{ type: "ledger_undo", change_id: 43 }, 0]);
  });

  test("Undo stays when nothing was done: only looked at, or refused", async () => {
    await open("library");
    kept(42);
    await flip("place-2-on", false);
    replies.set_pi_extension = { ok: false, error: "unknown" };
    view.do(cx, { type: "set_pi_extension", name: "shell", on: false });
    await settle();
    view.load(cx, { type: "skill_list", edit_path: "/s" }, () => {});
    view.do(cx, { type: "skill_verify", name: "review" });
    await settle();
    expect(undoes()).toBe(1);
  });

  test("the default of an extension is never changed together with choices that Undo is for", async () => {
    const listed = (own: boolean) => ({ ...REPLIES.catalog_list, tools: [tool("extension:model-rules", "extensions")], compare: { workspaces: ["", "/code/one"], tools: [{ id: "extension:model-rules", in: [own ? { on: true, source: "workspace" } : { on: true, source: "global" }] }] } });
    replies.catalog_list = listed(true);
    await open("library");
    await go("Extensions");
    expect([last(bulk("everywhere-off"), "disabled"), last(bulk("everywhere-off"), "tooltip")]).toEqual([true, "Switch its default off first: Undo is only for what is set for each place."]);
    // with nothing set for a place, the default is all there is to it
    replies.catalog_list = listed(false);
    view.refresh();
    await settle();
    await press("everywhere-off");
    expect(sentTo()).toEqual([["set_pi_extension", "model-rules", false]]);
  });

  test("a prompt of Deckhand's is not said to be on where a project may have its own of that name", async () => {
    const [bundled, own] = [tool("prompt:pi:go", "prompts"), off("prompt:go", "prompts", "missing")];
    replies.catalog_list = { ...REPLIES.catalog_list, tools: [bundled, own, tool("prompt:pi:other", "prompts")] };
    update({ workspaces: { ...CORE.workspaces, items: [...CORE.workspaces.items, { id: 3, label: "Three", group: "projects", cwd: "/code/three", hidden: true }] } }); // goes by the default, and is not asked about
    const [library, two] = [hold("catalog_list"), hold("catalog_list")];
    await open("library");
    view.set(cx, { kind: 2, chosen: "prompt:pi:go" });
    await library(replies.catalog_list);
    const second = () => [on("place-2-on"), last(named("Switch", "place-2-on")[0], "disabled")];
    expect([second(), on("place-1-on"), sent.at(-1)]).toEqual([[false, true], true, { type: "catalog_list", project_id: 2, kind: "prompts" }]);
    await two({ tools: [off("prompt:pi:go", "prompts", "restricted"), tool("prompt:go", "prompts")] });
    expect([second(), words().includes("Not allowed here"), words().includes("On in 2 of 3"), last(named("Button", "everywhere-off")[0], "disabled")]).toEqual([[false, true], true, true, false]);
    rig.sent = [];
    update({ workspaces: { ...now.workspaces } });
    await settle();
    expect(sent).toEqual([]);
    // one that no project has its own of goes by the default without being asked about
    rig.sent = [];
    await go("prompt:pi:other, on in 3 of 3");
    expect([second(), sent]).toEqual([[true, false], []]);
  });

  test("subagents of one name in two projects are each their own project's", async () => {
    const id = "profile:project:review";
    const at = (name: string) => `/code/${name}/.deckhand/agents/review.md`;
    const profile = (name: string) => ({ id: "review", name: "Review", role: "review", scope: "project", description: `Reviews ${name}`, archived: false, path: at(name), hash: name, project_cwd: `/code/${name}` });
    const listed = (name: string, one = tool(id, "subagents")) => ({ ...one, origin: at(name) });
    const gone = { ...settings.subagent_profiles[0], description: "An archived one", archived: true };
    update({ settings: { ...settings, subagent_profiles: [{ ...settings.subagent_profiles[0], description: "Works" }, profile("one"), profile("two"), gone] } });
    const answer = async (name: string) => {
      replies.catalog_list = { ...REPLIES.catalog_list, tools: [listed(name), tool("subagent:worker", "subagents")] };
      view.refresh();
      await settle();
      last(named("Tabs", "place-kinds")[0], "on_select")(1, cx);
    };
    await tools();
    await answer("one");
    expect(["Reviews one", "Reviews two", "Works", "An archived one"].map((text) => words().includes(text))).toEqual([true, false, true, false]);
    await go("Two");
    await answer("two");
    expect(["Reviews one", "Reviews two"].map((text) => words().includes(text))).toEqual([false, true]);
    // the library has one row for both, and says so; what is done with a file is done with that one
    replies.catalog_list = { ...REPLIES.catalog_list, tools: [listed("one", off(id, "subagents", "missing"))] };
    view.show("library", cx);
    await settle();
    view.set(cx, { kind: 1, chosen: id, unfolded: "about" });
    expect(["Reviews one", "Reviews two", "2 projects each have their own"].map((text) => words().includes(text))).toEqual([false, false, true]);
    for (const [i, name] of [[1, "one"], [2, "two"]] as const) {
      expect(words().some((text) => String(text).startsWith(at(name)))).toBe(true);
      rig.sent = [];
      await press(`profile-${i}-edit`);
      expect(sent[0]).toEqual({ type: "subagent_profiles_get", edit_path: at(name) });
      view.dialog.dismiss();
      await settle();
    }
  });

  test("a refusal is said, and the switch is as it was", async () => {
    await open("library");
    replies.catalog_set_activations = { ok: false, error: "the file changed" };
    await flip("default-on", false);
    expect([toasts, on("default-on")]).toEqual([[["the file changed", "danger"]], true]);
  });

  test("the other way round: a place, and its tools; the policy too", async () => {
    await open("library");
    await choose("library-by", "By project");
    expect(labels()).toEqual(["All settings", "Add and edit tools", "Defaults", "Chats, 2 set here", "One, 1 set here", "Two"]);
    rig.sent = [];
    await go("Two");
    expect(sent).toEqual([{ type: "catalog_list", project_id: 2, compare: true }]);
    await flip("tool-1-on", false);
    await flip("tools-policy-on", true);
    await press("tools-policy-inherit");
    await go("Defaults");
    await flip("tool-1-on", false);
    expect(changes()).toEqual([
      { type: "catalog_set_activations", changes: ["2/skill:review=off"] }, { type: "catalog_set_policy", project_id: 2, managed_only: "on" }, { type: "catalog_set_policy", project_id: 2, managed_only: "inherit" },
      { type: "catalog_set_activations", changes: ["0/skill:review=off"] },
    ]);
    // a project that goes while it is shown leaves the defaults
    await go("Two");
    update({ workspaces: { ...CORE.workspaces, items: CORE.workspaces.items.filter(({ id }) => id !== 2) } });
    await settle();
    expect([view.placed, view.catalog === null]).toEqual([0, false]);
  });

  test("a project's tools are its own alone: what it has, what was set there, and what it can have", async () => {
    replies.catalog_list = { ...REPLIES.catalog_list, tools: [tool("skill:a", "skills"), off("skill:b", "skills", "workspace"), off("skill:c", "skills"), off("skill:d", "skills", "restricted"), off("skill:e", "skills", "missing")] };
    await tools();
    expect([view.page, sent.filter(({ type }) => type === "catalog_list"), now.ui.settings_page]).toEqual(["project_tools", [{ type: "catalog_list", project_id: 1 }], null]);
    expect(words()).toContain("Tools in One");
    const said = JSON.stringify(all(named("ListDetailShell")[0].calls.find(({ name }) => name === "detail")!.args[0]).map(({ args }) => args.filter((arg) => typeof arg === "string")));
    for (const other of ["Two", "Chats", "Add and edit tools"]) expect([other, said.includes(other)]).toEqual([other, false]);
    expect(named("Switch").map(({ args }) => args[0])).toEqual(["tool-0-on", "tool-1-on", "tool-3-on", "tools-policy-on"]); // `c` is to be added, and `e` is another project's
    await flip("tool-0-on", false);
    await press("tool-1-inherit");
    await press("tool-2-add");
    expect(sentTo()).toEqual([["1/skill:a=off"], ["1/skill:b=inherit"], ["1/skill:c=on"]]);
    // one that is not on screen, and Chats
    await go("Two");
    await flip("tool-0-on", false);
    await go("Chats");
    await flip("tool-0-on", false);
    expect(sentTo().slice(3)).toEqual([["2/skill:a=off"], [`${CHATS}/skill:a=off`]]);
    await press("project-tools-library");
    expect([view.page, view.by]).toEqual(["library", "tool"]);
  });

  test("they are those of what is on screen: a chat's are Chats', and another machine's are not here", async () => {
    update({ tools: { ...CORE.tools, project: { id: CHATS, label: "Chats", workspace: "/chats" } } });
    await tools();
    expect([words().includes("Tools in Chats"), sent.filter(({ type }) => type === "catalog_list")]).toEqual([true, [{ type: "catalog_list", project_id: CHATS }]]);
    for (const project of [{ id: 77, label: "Far", workspace: "" }, null]) {
      update({ tools: { ...CORE.tools, project } });
      await settle();
      expect([named("EmptyState").length, named("Switch")]).toEqual([1, []]);
    }
  });

  test("Project Settings leads to the tools of the project that is chosen there, and back", async () => {
    await open("project");
    await go("Two");
    await press("project-tools-open");
    expect([view.page, words().includes("Tools in Two")]).toEqual(["project_tools", true]);
    await press("project-tools-settings");
    expect([view.page, view.planTarget.id]).toEqual(["project", 2]);
  });

  test("a hidden project's tools are its own too, and never those of the project on screen", async () => {
    update({ workspaces: { ...CORE.workspaces, items: CORE.workspaces.items.map((one) => (one.id === 2 ? { ...one, hidden: true } : one)) } });
    await open("project");
    await go("Two");
    await press("project-tools-open");
    expect([words().includes("Tools in Two"), list().filter((one) => last(one, "selected")).map((one) => last(one, "label"))]).toEqual([true, ["Two"]]);
    await flip("tool-1-on", false);
    expect(sentTo()).toEqual([["2/skill:review=off"]]);
  });

  test("the last that was pressed is what is shown, whenever the core says where it points", async () => {
    // the library was pressed, and then a project's tools before the core had heard
    const answer = hold("set_focus");
    await tools();
    focus("settings_tools");
    await settle();
    expect(view.page).toBe("project_tools");
    focus("settings");
    await answer();
    expect(view.page).toBe("project_tools");
    // pressed the other way round, it is what the core points at when it has done both
    const both = hold("set_focus");
    await tools();
    focus("settings_tools");
    await both({ ok: false }); // (so that the answer changes nothing itself)
    expect(view.page).toBe("library");
    // open on another page, and pressed twice
    await tools();
    expect(view.page).toBe("project_tools");
    view.show("web", cx);
    await tools();
    expect(view.page).toBe("project_tools");
    focus("settings_tools");
    await settle();
    expect(view.page).toBe("library");
    // closed, nothing of it is left to open it again
    await escape();
    expect([now.ui.settings_open, now.ui.settings_page, view.shell.is_open()]).toEqual([false, null, false]);
  });
});

describe("a library with much in it", () => {
  const KINDS = ["skills", "prompts", "extensions", "subagents"];
  const many = <T>(count: number, make: (i: number) => T) => Array.from({ length: count }, (_, i) => make(i));
  /** `size` of all there is: 1 is 120 skills, 100 that were removed and 200 tools in the catalog, and as much of the rest. */
  const load = (size = 1) => {
    const [half, full] = [60 * size, 100 * size];
    const skill = (i: number, more: any) => ({ id: `s${i}`, name: `s${i}`, status: "active", enabled: true, trusted: true, version: 1, path: `/s/s${i}/SKILL.md`, description: "Does", harness: "claude", projects: ["/code/one"], ...more });
    replies.adoption_list = { adoptions: many(full, (i) => ({ id: `b${i}`, kind: i % 2 ? "skill_removed" : "native_skill_removed", source_path: `/s/lost${i}`, restored: false })) };
    replies.catalog_list = {
      ...REPLIES.catalog_list,
      tools: many(200 * size, (i) => tool(["skill:s", "prompt:pi:p", "extension:e", "subagent:a"][i % 4] + (i >> 2), KINDS[i % 4])),
      compare: { workspaces: ["", ...many(30, (i) => `/code/p${i}`)], tools: many(200 * size, (i) => ({ id: ["skill:s", "prompt:pi:p", "extension:e", "subagent:a"][i % 4] + (i >> 2), global_on: true, differs: true, in: many(30, () => ({ on: false, source: "workspace" })) })) },
    };
    update({
      workspaces: { selected: 1, items: [...CORE.workspaces.items, ...many(30, (i) => ({ id: 100 + i, name: `p${i}`, label: `p${i}`, group: "projects", cwd: `/code/p${i}` }))] },
      settings: {
        ...settings,
        skills: [...many(half, (i) => skill(i, { source: "deckhand" })), ...many(half, (i) => skill(half + i, { source: "native" }))],
        plugins: many(full, (i) => ({ harness: "claude", account: "", name: `p${i}`, enabled: true })),
        mcp_servers: many(full, (i) => ({ harness: "claude", account: "", name: `m${i}`, transport: "stdio", origin: "/x" })),
        subagent_profiles: many(half, (i) => ({ id: `a${i}`, name: `a${i}`, role: `a${i}`, scope: "global", path: `/a/a${i}.md`, hash: "h", project_cwd: "" })),
        subagent_native: many(half, (i) => ({ name: `n${i}`, harness: "claude", scope: "global", path: `/n/n${i}.md` })),
      },
    });
  };
  /** How many tools of a place are shown. */
  const switched = () => named("Switch").filter(({ args }) => /^tool-\d+-on$/.test(args[0])).length;
  /** Of each card, how many rows of a list it has. */
  const listed = () => Object.fromEntries(named("SettingsGroup").map((card) => [card.args[0], card.calls.flatMap(({ args }) => args.flat()).filter((one) => one?.drawn?.component === "SettingRow" && /-\d+$/.test(one.drawn.args[0])).length]));
  const PLACES = ["tools", "tools/MCP servers", "tools/Extensions & plugins", "tools/Subagents", "project", "library", "project_tools"];

  test("shows no more than a page of any list, and one row for all that was removed", async () => {
    load();
    await open("tools");
    expect(listed()).toMatchObject({ "Shared skills": 25, "In the agents' own folders": 25, Removed: 0, Prompts: 25 });
    expect(named("SettingRow").filter(({ args }) => String(args[0]).startsWith("removed")).map(({ args }) => args[1])).toEqual(["Removed backups (100)"]);
    await open("tools/MCP servers");
    expect(listed()["Claude Code's MCP servers"]).toBe(25);
    await open("tools/Extensions & plugins");
    expect(listed()).toMatchObject({ Plugins: 25 });
    await open("tools/Subagents");
    expect(listed()).toMatchObject({ Subagents: 25, "In the agents' own folders": 25 });
    await open("project_tools");
    expect([switched(), named("Tabs", "place-kinds")[0].args[1][0]]).toEqual([25, "Skills 50"]);
    await open("library");
    const inList = () => named("Row").filter((one) => /, on in /.test(last(one, "label") ?? "")).length;
    expect(inList()).toBe(25);
    await press("page-library-0");
    expect(inList()).toBe(50);
  });

  test("shows more when asked, and starts again for another tab, project or filter", async () => {
    load();
    await open("tools");
    const shown = () => listed()["Shared skills"];
    const more = () => named("Button").filter(({ args }) => args[0] === "page-skills").map((one) => last(one, "label"))[0];
    expect(more()).toBe("Show more (35 remaining)");
    const RESETS: [string, () => any][] = [
      ["a filter", async () => { view.filters.state.set_value("local"); last(named("Select", view.filters.state)[0], "on_change")("local", cx); }],
      ["the filters gone", () => press("tools-clear")],
      ["words", () => view.finder.set_value("s")],
      ["a project", () => scope("1")],
      ["a tab", async () => { view.turn(cx, { tab: 1 }); view.turn(cx, { tab: 0 }); }],
      ["a page", async () => { view.show("web", cx); view.show("tools", cx); }],
    ];
    for (const [name, reset] of RESETS) {
      await press("page-skills");
      expect([name, shown(), more()]).toEqual([name, 50, "Show more (10 remaining)"]);
      await reset();
      await settle();
      expect([name, shown()]).toEqual([name, 25]);
    }
    view.finder.set_value("");
    await press("page-skills");
    await press("page-skills");
    expect([shown(), more()]).toEqual([60, undefined]); // all of them, each once
    expect(new Set(ids()).size).toBe(ids().length);

    await press("removed-more");
    expect(listed().Removed).toBe(20);
    expect(last(named("Button", "page-removed")[0], "label")).toBe("Show more (80 remaining)");
    await press("page-removed");
    expect(listed().Removed).toBe(40);
    rig.sent = [];
    await press("removed-39-restore");
    expect(changes()).toEqual([{ type: "adoption_restore", id: "b39" }]);
    await press("removed-more");
    expect(listed().Removed).toBe(0);

    await open("project_tools");
    await press("page-place-tools");
    expect(switched()).toBe(50);
    last(named("Tabs", "place-kinds")[0], "on_select")(4, cx);
    last(named("Tabs", "place-kinds")[0], "on_select")(0, cx);
    expect(switched()).toBe(25);
  });

  test("a draw asks the window for no more, however much there is, and is quick", async () => {
    /** Draws a place, and says how often a control was asked for its value, and how long the quickest of a few took. */
    const cost = async (place: string, size: number) => {
      await start();
      load(size);
      await open(place);
      await scopeTo(place);
      let asked = 0;
      for (const one of [view.finder, view.projectSearch, view.scope, view.filters.state, view.filters.harness]) {
        const { value } = one;
        one.value = () => (asked++, value());
      }
      view.render(cx);
      const reads = asked;
      const took = Array.from({ length: 5 }, () => { const from = Bun.nanoseconds(); view.render(cx); return (Bun.nanoseconds() - from) / 1e6; });
      return { reads, ms: Math.min(...took) };
    };
    const scopeTo = async (place: string) => { if (place.startsWith("tools")) await scope("1"); };
    for (const place of PLACES) {
      const [one, ten] = [await cost(place, 1), await cost(place, 10)];
      expect([place, ten.reads]).toEqual([place, one.reads]);
      expect([place, one.reads < 25]).toEqual([place, true]);
      expect([place, one.ms < 20]).toEqual([place, true]);
    }
  });

  test("a tool of the catalog is found by its id, and none of another project's", async () => {
    load();
    await open("tools");
    expect([view.tool("skill:s7")?.name, view.tool("skill:none")]).toEqual(["skill:s7", undefined]);
    const late = hold("catalog_list");
    await scope("1");
    expect(view.tool("skill:s7")).toBeUndefined();
    await late({ ...REPLIES.catalog_list, tools: [tool("skill:s7", "skills", "workspace")] });
    expect([view.tool("skill:s7").resolution.source, view.tool("skill:s8")]).toEqual(["workspace", undefined]);
  });
});
