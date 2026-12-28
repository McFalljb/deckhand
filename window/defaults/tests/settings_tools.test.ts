// Settings: skills, prompts, MCP servers, extensions, subagents and mods, and what is true of all of its files. (What draws
// them: settings_core.ts. The commands of the library are not built in every core yet: `core.on` answers for them.)
import { beforeEach, describe, expect, test } from "bun:test";
import { readdirSync, readFileSync } from "node:fs";
import type { AdoptReply, AdoptionsReply, ToolsReply, AdoptRow, CommandName, NativeRow, ProfileRow, SkillRow } from "../../../schema/v2/protocol.gen.js";
import { all, type Drawn, last, ROOT, STATES } from "./load";
import { changes as asked, copied, core, cx, draw, escape, field, fill, focus, LATER, model, named, old, open, press, ran, redrawn, refuse, SEEN, sent, settle, setUi, show, start, sure, toasts, view, WINDOW_ANSWERS } from "./settings_core";
const { index, TABS } = model;

const H = (letter: string) => letter.repeat(64);
const files = (more: object = {}) => ({ count: 1, bytes: 9, trusted: true, changed: false, hash: H("f"), ...more });
const skill = (id: string, more: object = {}) => ({ skill: id, description: `Does ${id}`, version: 3, status: "active", origin: "user", by_agent: false, locked: false, pinned: false, uses: 0, files: files(), atlas_may_change: false, scope: { all: true }, path: `/s/${id}/SKILL.md`, hash: H("a"), ...more }) as SkillRow;
const profile = (role: string, more: object = {}) => ({ role, scope: { kind: "everywhere" }, builtin: false, customized: false, read_only: false, fields: { description: `Is ${role}` }, tokens: 10, path: `/a/${role}.md`, hash: H("d"), problems: [], ...more }) as ProfileRow;
const native = (kind: string, name: string, more: object = {}) => ({ kind, name, harness: "claude", in_deckhand: false, can_archive: true, path: `/n/${name}.md`, ...more }) as NativeRow;
const mod = (id: string, state: string, more: object = {}) => ({ [id]: { about: { plugin: id, name: id.toUpperCase(), version: "1", state, package: H("1"), capabilities: ["display"], errors: 0, ...more }, shown: { bars: [], styles: [], actions: [] }, data: {} } });
const LIBRARY = {
  skills: [skill("review", { files: files({ changed: true }) }), skill("draft", { status: "draft", locked: true }), skill("old", { status: "archived" }), skill("odd", { scope: undefined, status: "stale", shadowed_by: [{ harness: "codex", wins: true }] })],
  profiles: [
    profile("worker", { builtin: true, customized: true, title: "Worker", fields: { description: "Works", thinking: "high", mode: "writer", harnesses: { harnesses: ["pi"] } } }),
    profile("mine", { scope: { kind: "project", project: "prj_1" }, shadowed_by: [{ harness: "pi", wins: true }] }), profile("gone", { archived: 1000 }), profile("fixed", { read_only: true }),
  ],
  native: [native("skill", "own"), native("skill", "review", { in_deckhand: true, links: ["/l/review"] }), native("agent_profile", "Helper Two"), native("agent_profile", "worker", { in_deckhand: true, can_archive: false }), native("mcp_server", "docs", { transport: "stdio" }), native("plugin", "lint", { on: true }), native("plugin", "odd")],
  refreshing: false,
};
const PLUGINS = { ...mod("m", "waiting_for_review", { asks_for: ["exec"], can_revert: true }), ...mod("n", "running"), ...mod("o", "disabled"), ...mod("p", "quarantined"), ...mod("q@00000000000000a2", "running"), ...mod("r", "running", { archived: true }) };
const TOOL = { on: true, managed: true, locked: false, state: "loaded", everywhere: "on", here: "inherit", applies: "live" };
const PROMPTS = [{ ...TOOL, tool: "prompt:pi:go", name: "go", kind: "prompts", origin: "/p/go.md", harnesses: ["pi"] }, { ...TOOL, tool: "prompt:pi:here", name: "here", kind: "prompts", origin: "inside", project: "prj_1" }];
const LOOKS = ["view.focus", "agent.rule.list", "library.tools", "library.adoptions", "agent.profile.list", "skill.list", "file.open", "plugin.check"];
const CAN = [
  "skill.write", "skill.graduate", "skill.scope", "skill.trust", "skill.verify", "skill.remove", "skill.purge", "skill.adopt", "library.prompt_create", "library.adoption_restore", "library.adoption_purge", "agent.extension", "setting.set",
  "agent.profile.create", "agent.profile.set", "agent.profile.clone", "agent.profile.archive", "agent.profile.purge", "agent.profile.adopt", "plugin.set_enabled", "plugin.allow_hide_rows", "plugin.pause_all", "plugin.reload", "plugin.disable", "plugin.revert", "ledger.undo",
];
const NOTHING = Object.fromEntries([...Object.keys(SEEN), "library", "plugins", "tools", "actions"].map((name) => [name, undefined]));
const TEXT = "1. Read\n2. Check\n";
const HEAD = "---\nname: worker\nx: kept\n---\n";
const backup = (i: number, kind: string, more: object = {}) => ({ backup: `adopt_${i}`, name: `lost${i}`, kind, at: 1000, archived: true, source: `/s/lost${i}`, ...more });

/** The files as they are, whatever the view had: what a form reads. */
let disk: { skills: SkillRow[]; profiles: ProfileRow[] };
let found: Partial<AdoptRow>[];
let backups: object[];
let changed = 0;
const change = (): { change: `chg_${number}` } => ((changed += 1), show({ atlas: { last_change: `chg_${changed}` } }), { change: `chg_${changed}` });
async function begin(views: object = {}) {
  changed = 40;
  disk = { skills: LIBRARY.skills.map((one) => ({ ...one, text: TEXT })), profiles: LIBRARY.profiles.map((one) => ({ ...one, text: `${HEAD}Work.\n` })) };
  found = [{ name: "own", source: "/n/own.md", to: "/s/own", can_archive: true, archived: false, files: ["a.sh"] }];
  backups = [backup(1, "skill"), backup(2, "instructions"), backup(3, "skill", { restored: 5 })];
  await start({ library: LIBRARY, plugins: PLUGINS, settings: { ...SEEN.settings, settings: [...SEEN.settings!.settings, { name: "subagent_hours", value: 24 }] }, tools: { place: { project: "prj_1" }, harnesses: [{ harness: "pi", name: "pi", installed: true, can: {}, isolation: "yes", terminals: true, models: ["a/model"] }], tools: [], managed_only: { everywhere: false, here: "inherit", on: false }, instruction_files: [], templates: [], links: [] }, actions: { can: [...LOOKS, ...CAN] }, ...views });
  core.on("library.tools", () => ({ tools: PROMPTS, managed_only: { everywhere: false, here: "inherit", on: false } }) as ToolsReply);
  core.on("library.adoptions", () => ({ backups }) as AdoptionsReply);
  core.on("skill.list", ({ edit }) => ({ skills: disk.skills.filter((one) => !edit || one.skill === edit), native: [] }));
  core.on("agent.profile.list", ({ edit }) => ({ profiles: disk.profiles.filter((one) => !edit || one.role === edit), native: (view.views.library?.native ?? LIBRARY.native).filter((one) => one.kind === "agent_profile"), templates: [{ template: "blank", title: "Blank", fields: {} }, { template: "docs-writer", title: "Docs writer", fields: { description: "Writes docs" } }] }));
  for (const type of ["skill.write", "skill.graduate", "skill.scope"] as const) core.on(type, ({ skill }: { skill: string }) => ({ skill, version: 4, status: "active", ...change() }));
  core.on("skill.trust", ({ which }) => ({ trusted: "skill" in which ? [which.skill] : ["review"], failed: [] }));
  core.on("skill.verify", () => ({ problems: [], checks: [["bun", "test"]], digest: H("c"), state: "not_run", missing: ["jq"] }));
  core.on("skill.adopt", ({ digest }) => ({ items: found, digest: H("e"), done: Boolean(digest) }) as AdoptReply);
  core.on("skill.remove", ({ skill }) => ({ items: [{ ...found[0], name: skill }], digest: H("e"), done: true, ...change() }) as AdoptReply);
  for (const type of ["agent.profile.create", "agent.profile.set", "agent.profile.clone", "agent.profile.archive"] as const) core.on(type, ({ role }: { role: string }) => ({ role, path: `/a/${role}.md`, ...change() }));
  core.on("agent.profile.adopt", () => ({ items: found, digest: H("e"), done: true, ...change() }) as AdoptReply);
  core.on("library.prompt_create", () => ({ path: "/p/new.md", ...change() }));
  core.on("ledger.undo", () => ({ undone: ["chg_1"], skipped: [] }));
  core.on("file.open", () => ({ tab: "tab_1", session: "ses_1" }));
  core.on("plugin.check", () => ({ plugins: Object.values(PLUGINS).map((one: any) => one.about), enabled: true, paused: false }));
  core.on("plugin.reload", () => ({ plugins: [], enabled: true, paused: false }));
  core.on("plugin.disable", () => ({ warnings: ["A page of it is open"] }));
  core.on("plugin.revert", ({ plugin }) => ({ plugin, package: H("2"), state: "running", went_back: true }));
}
beforeEach(() => begin());

const READS = ["library.tools", "library.adoptions", "agent.rule.list", "agent.profile.list", "skill.list"];
const changes = () => asked().filter(({ type }) => !READS.includes(type));
const ids = () => draw().filter((one) => ["Button", "IconButton", "Switch", "SettingRow"].includes(one.component)).map((one) => one.args[0]);
const texts = () => named("Text").map(({ args }) => args[0]);
const off = (id: string) => last([...named("Switch", id), ...named("Button", id)][0], "disabled");
const pillsOf = (id: string) => all(named("SettingRow", id)[0].args[2]).filter(({ component }) => component === "StatusPill").map(({ args }) => args[1]);
const library = (more: object) => (show({ library: { ...LIBRARY, ...more } }), settle());
const scope = async (project: string) => (view.scope.set_value(project), last(named("Select", view.scope)[0], "on_change")(project, cx), await settle());
/** Shows the details of one. */
const more = async (id: string) => void (view.unfolded === id || (await press(`${id}-more`)));
/** What the form says, and whether it can be sent. */
const form = () => named("FormModal", view.dialog)[0];
const blocked = () => last(form(), "submit_disabled");
const says = () => all({ drawn: form() }).filter(({ component }) => component === "Text").map(({ args }) => args[0]);
const cleared = () => void (sent.length = 0);
const stale = () => refuse("stale", "words of the core's that nothing goes by");
/** An answer that comes when the test has it come. */
const later = (type: CommandName, reply: () => unknown) => {
  core.on(type, () => LATER);
  return { answer: async () => (core.finish(core.running(type), reply() as Parameters<typeof core.finish>[1]), await settle()) };
};
const REVIEW = { skill: "review", version: 3, hash: H("a") };
const WORKER = { role: "worker", scope: { kind: "everywhere" } };

describe("skills", () => {
  test("one is saved over the text that was read, and only what was typed otherwise", async () => {
    await open("tools");
    await more("skill:review");
    disk.skills[0] = { ...disk.skills[0], version: 7, hash: H("b") }; // (as it is by now, not as the list has it)
    await press("skill:review-edit");
    await fill({ body: "1. New\n2. Steps\n" });
    expect(asked().filter(({ type }) => type.startsWith("skill."))).toEqual([{ type: "skill.list", edit: "review" }, { type: "skill.write", op: "update", skill: "review", body: "1. New\n2. Steps\n", version: 7, hash: H("b") }]);
    cleared();
    await press("skill:review-edit");
    await fill({});
    expect([changes(), view.dialog.is_open()]).toEqual([[], false]); // nothing was typed
  });

  test("one that changed meanwhile keeps what was typed, shows what is there, and is saved by a second press", async () => {
    await open("tools");
    await more("skill:review");
    await press("skill:review-edit");
    core.on("skill.write", stale);
    disk.skills[0] = { ...disk.skills[0], version: 9, hash: H("9"), text: "Somebody else's" };
    await fill({ body: "Mine" });
    expect([field("body").value(), view.dialog.is_open(), says().some((text) => text.includes("Somebody else's")), blocked()]).toEqual(["Mine", true, true, false]);
    core.on("skill.write", ({ skill }) => ({ skill, version: 10, status: "active" }));
    cleared();
    await fill({});
    expect([changes(), view.dialog.is_open()]).toEqual([[{ type: "skill.write", op: "update", skill: "review", body: "Mine", version: 9, hash: H("9") }], false]);
    // any other refusal leaves what was typed too, and says why in the form
    await press("skill:review-edit");
    core.on("skill.write", () => refuse("busy", "Not now"));
    cleared();
    await fill({ body: "Again" });
    expect([field("body").value(), says().includes("Not now"), asked().filter(({ type }) => type === "skill.list")]).toEqual(["Again", true, []]);
  });

  test("it can't be saved while what is there is still read, nor once that failed without a new look", async () => {
    await open("tools");
    await more("skill:review");
    await press("skill:review-edit");
    core.on("skill.write", stale);
    const reading = later("skill.list", () => ({ skills: [{ ...disk.skills[0], version: 9 }], native: [] }));
    await fill({ body: "Mine" });
    expect(blocked()).toBe(true);
    await reading.answer();
    expect([blocked(), field("body").value()]).toEqual([false, "Mine"]);
    core.on("skill.list", () => refuse("not_now", "The disk is gone"));
    await fill({});
    expect([says().includes("The disk is gone"), blocked(), field("body").value()]).toEqual([true, true, "Mine"]);
  });

  test("what is typed while it is saved stays, and goes over the file as it was saved", async () => {
    await open("tools");
    await more("skill:review");
    await press("skill:review-edit");
    const saving = later("skill.write", () => ({ skill: "review", version: 4, status: "active" }));
    await fill({ body: "First" });
    field("body").set_value("Second");
    disk.skills[0] = { ...disk.skills[0], version: 4, hash: H("4"), text: "First" };
    await saving.answer();
    expect([view.dialog.is_open(), field("body").value()]).toEqual([true, "Second"]);
    cleared();
    await fill({ body: TEXT }); // (as it was at first: that is a change now)
    expect(changes()).toEqual([{ type: "skill.write", op: "update", skill: "review", body: TEXT, version: 4, hash: H("4") }]);
  });

  test("who gets one: everywhere is said, none ticked is no answer, and what the form does not ask stays", async () => {
    disk.skills[0] = { ...disk.skills[0], scope: { projects: ["prj_2", "prj_9"] as `prj_${number}`[], models: ["gpt"] }, other_projects: 2 };
    await open("tools");
    await more("skill:review");
    await press("skill:review-share");
    expect([field("access").value(), field("projects").value(), last(form(), "description").includes("2 more projects"), last(form(), "description").includes("gpt")]).toEqual(["some", "prj_2\nprj_9", true, true]); // (one that is not here any more is not dropped unsaid)
    field("projects").set_value("");
    expect([view.missing().includes("tick one or more"), blocked()]).toEqual([true, true]);
    await fill({ projects: "prj_1\nprj_2", every: "some", harnesses: "pi\nantigravity" });
    const over = { type: "skill.scope", ...REVIEW };
    expect(changes()).toEqual([{ ...over, scope: { projects: ["prj_1", "prj_2"], harnesses: ["pi", "antigravity"], models: ["gpt"] } }]);
    disk.skills[0] = { ...disk.skills[0], scope: { projects: ["prj_2"] } };
    cleared();
    await press("skill:review-share");
    await fill({ access: "all" });
    expect(changes()).toEqual([{ ...over, scope: { all: true } }]);
    // the boxes are what sets them
    await press("skill:review-share");
    last(named("Checkbox", "tick-projects-0")[0], "on_change")(true, cx);
    expect(field("projects").value()).toBe("prj_1\nprj_2");
    await escape();
    // rules that can't be read are replaced also when nothing was touched
    await open("tools");
    await more("skill:odd");
    cleared();
    await press("skill:odd-share");
    await fill({});
    expect([changes().map(({ scope }) => scope), pillsOf("skill:odd")]).toEqual([[{ all: true }], ["Codex uses its own", "Unreadable rules"]]);
  });

  test("a draft is activated, one is locked, archived and deleted: each for the text that is on screen", async () => {
    await open("tools");
    await more("skill:draft");
    await press("skill:draft-activate");
    await press("skill:draft-lock");
    await more("skill:review");
    await press("skill:review-lock");
    await press("skill:review-archive");
    await sure();
    await press("skill:review-trust");
    await press("skill:review-remove");
    await sure();
    await more("skill:old");
    expect(ids().filter((id) => id.startsWith("skill:old-"))).toEqual(["skill:old-more", "skill:old-archive", "skill:old-remove"]);
    await press("skill:old-archive");
    await press("skill:old-remove");
    const before = changes().length;
    await sure();
    const [draft, gone] = [{ ...REVIEW, skill: "draft" }, { ...REVIEW, skill: "old" }];
    expect(changes()).toEqual([
      { type: "skill.graduate", ...draft }, { type: "skill.write", op: "update", ...draft, locked: false }, { type: "skill.write", op: "update", ...REVIEW, locked: true }, { type: "skill.write", op: "archive", ...REVIEW },
      { type: "skill.trust", which: { skill: "review" }, files: H("f") }, { type: "skill.remove", skill: "review", version: 3 }, { type: "skill.write", op: "unarchive", ...gone }, { type: "skill.purge", skill: "old", version: 3 },
    ]);
    expect(before).toBe(7); // the last one waited for the yes
  });

  test("all that wait are trusted by one command, just as they were shown", async () => {
    await open("tools");
    await press("skills-trust-all");
    expect([changes(), last(form(), "description").includes("review"), blocked()]).toEqual([[], true, false]);
    // another one changes under the question: that is not what was asked
    await library({ skills: [...LIBRARY.skills, skill("late", { files: files({ trusted: false }) })] });
    expect([blocked(), says().some((text) => text.includes("look again"))]).toEqual([true, true]);
    await fill({});
    expect(changes()).toEqual([]);
    view.dialog.close();
    await settle();
    // … nor other files of the same one
    await press("skills-trust-all");
    await library({ skills: [skill("review", { files: files({ changed: true, hash: H("0") }) })] });
    expect(blocked()).toBe(true);
    view.dialog.close();
    await library({ skills: LIBRARY.skills });
    core.on("skill.trust", () => ({ trusted: [], failed: [{ skill: "review", why: "unsafe" }] }));
    await press("skills-trust-all");
    await fill({});
    expect([changes(), toasts]).toEqual([[{ type: "skill.trust", which: { skill: "review" }, files: H("f") }], [["Not trusted: review (unsafe)", "danger"]]]);
    // archived ones, and those with no files, wait for nobody
    await library({ skills: [skill("old", { status: "archived", files: files({ trusted: false }) }), skill("bare", { files: files({ count: 0, trusted: false }) })] });
    expect(ids()).not.toContain("skills-changed");
  });

  test("an agent's own is copied as it was shown: held to that, under a free name", async () => {
    await open("tools");
    await press("native-skill-0-adopt");
    expect(field("name").value()).toBe("own");
    await fill({ access: "here" });
    const source = { which: { source: "/n/own.md" } };
    expect(changes()).toEqual([{ type: "skill.adopt", ...source, scope: { all: true } }, { type: "skill.adopt", ...source, scope: { projects: ["prj_1"] }, digest: H("e"), name: "own", archive_source: true, links_too: true }]);
    expect(toasts).toEqual([["1 skill copied", "success"]]);
    // a taken name
    found = [{ ...found[0], name: "review", skipped: "There is one", can_archive: false }];
    await press("native-skill-1-adopt");
    expect([field("name").value(), view.form.fields.some(({ key }: { key: string }) => key === "original")]).toEqual(["review-imported", false]);
    for (const [name, can] of [["review", false], ["draft", false], ["No Good", false], ["fine", true]] as const) expect([name, (field("name").set_value(name), !blocked())]).toEqual([name, can]);
    // it changed since it was looked at: what was typed stays, and it says so
    core.on("skill.adopt", stale);
    await fill({ name: "fine" });
    expect([field("name").value(), says().some((text) => text.includes("look again"))]).toEqual(["fine", true]);
    view.dialog.dismiss();
    await settle();
    core.on("skill.adopt", () => ({ items: [{ ...found[0], name: "own", skipped: "It has no steps" }], digest: H("e"), done: false }) as AdoptReply);
    await press("native-skill-0-adopt");
    expect([view.form, toasts.at(-1)]).toEqual([null, ["It has no steps", "warning"]]);
    cleared();
    await press("native-skill-1-remove");
    await sure();
    expect(changes()).toEqual([{ type: "skill.remove", skill: "review", native: "/n/review.md", links_too: true }]);
  });

  test("all of them are copied by one command, with what is left out said before", async () => {
    found = [found[0], { ...found[0], name: "bad", failed: "Not readable" }];
    await open("tools");
    await press("skills-adopt-all");
    expect(last(form(), "description")).toBe("1 skill · own · Not copied: bad (Not readable)");
    await fill({ original: "keep" });
    const every = { type: "skill.adopt", which: { all: true }, scope: { all: true } };
    expect(changes()).toEqual([every, { ...every, digest: H("e"), archive_source: false, links_too: false }]);
    expect(toasts).toEqual([["Not copied: bad (Not readable)", "danger"]]);
    found = [];
    await press("skills-adopt-all");
    expect([view.form, toasts.at(-1)![1]]).toEqual([null, "warning"]);
  });

  test("what a check says is of the project it was asked for, and of no other", async () => {
    const said = () => texts().filter((text) => /^It is (not )?well formed/.test(text));
    await open("tools");
    await scope("prj_1");
    await more("skill:review");
    const reply = (state: import("../../../schema/v2/protocol.gen.js").CheckState) => ({ problems: [], checks: [["bun", "test"]], digest: H("c"), state });
    const slow = later("skill.verify", () => reply("passed"));
    await press("skill:review-verify");
    await scope("prj_2");
    await more("skill:review");
    await slow.answer();
    expect([said(), view.verified]).toEqual([[], null]);
    core.on("skill.verify", () => ({ ...reply("failed"), problems: ["Step 2 is missing"], last: { state: "failed", at: 1, results: [{ command: "bun test", state: "failed", output: "1 fail", truncated: false }] } }));
    await press("skill:review-verify");
    expect([said(), texts().includes("Step 2 is missing"), texts().includes("1 fail"), texts().some((text) => String(text).includes("a copy of /code/two"))]).toEqual([["It is not well formed · Failed"], true, true, true]);
    cleared();
    await press("skill:review-run");
    expect(changes()).toEqual([{ type: "skill.verify", skill: "review", project: "prj_2", run: true, checks: H("c") }]);
    await scope("0");
    await more("skill:review");
    expect(said()).toEqual([]);
    await press("skill:review-verify");
    expect([changes().at(-1), ids().includes("skill:review-run")]).toEqual([{ type: "skill.verify", skill: "review" }, false]); // in no project there is nothing to run them in
  });

  test("what was removed comes back, or goes for good; the instructions' are not among it", async () => {
    await open("tools");
    await press("removed-more");
    expect(ids().filter((id) => /^removed-\d+$/.test(id))).toEqual(["removed-0"]);
    await press("removed-0-restore");
    await press("removed-0-purge");
    expect(changes()).toHaveLength(1);
    await sure();
    expect(changes()).toEqual([{ type: "library.adoption_restore", backup: "adopt_1" }, { type: "library.adoption_purge", backup: "adopt_1" }]);
    core.on("library.adoptions", () => refuse("not_now", "Unreadable backups"));
    await open("tools");
    expect(texts()).toContain("Unreadable backups");
  });

  test("a new skill and a new prompt are for the project that is chosen, and nowhere else once that is gone", async () => {
    await open("tools");
    await scope("prj_2"); // One is on screen
    await press("skill-add");
    expect(field("access").value()).toBe("here");
    field("name").set_value("Not This");
    field("description").set_value("d");
    expect(blocked()).toBe(true);
    await fill({ name: "s" });
    await press("prompt-add");
    await fill({ name: "go" });
    expect(changes().slice(0, 2)).toEqual([expect.objectContaining({ type: "skill.write", op: "add", skill: "s", description: "d", scope: { projects: ["prj_2"] } }), { type: "library.prompt_create", name: "go", harness: "pi", scope: { kind: "project", project: "prj_2" } }]);
    expect([changes().at(-1), view.shell.is_open()]).toEqual([{ type: "file.open", path: "/p/new.md" }, false]);
    for (const [tab, id] of [[0, "skill-add"], [0, "prompt-add"], [3, "profile-add"]] as const) {
      await begin();
      await open("tools");
      await scope("prj_2");
      view.turn(cx, { tab });
      await settle();
      await press(id);
      for (const key of ["name", "role", "description"]) if (view.form.fields.some((one: { key: string }) => one.key === key)) field(key).set_value("x");
      expect([id, blocked()]).toEqual([id, false]);
      show({ projects: { prj_2: undefined } });
      await settle();
      cleared();
      await fill({});
      expect([id, blocked(), changes()]).toEqual([id, true, []]);
    }
  });
});

describe("subagents", () => {
  test("only the rules that were touched are sent, and the prompt under the head the file has", async () => {
    await open("tools/Subagents");
    await more("profile:worker");
    await press("profile:worker-edit");
    expect([field("text").value(), field("every").value(), field("harnesses").value()]).toEqual(["Work.\n", "some", "pi"]);
    await fill({ other_provider: "yes", fallback_models: "a/x, b/y", without_tools: "bash", tools: "read, bash", access: "some", projects: "prj_2", mode: "read-only" });
    const set = { type: "agent.profile.set", ...WORKER, hash: H("d") };
    expect(changes()).toEqual([{ ...set, fields: { mode: "read-only", other_provider: true, fallback_models: ["a/x", "b/y"], without_tools: ["bash"], tools: { tools: ["read", "bash"] }, projects: { projects: ["prj_2"] } } }]);
    cleared();
    disk.profiles[0] = { ...disk.profiles[0], fields: { tools: { tools: ["read"] }, skills: ["review"], mode: "strange" } };
    await press("profile:worker-edit");
    await fill({ text: "Do.\n", tools: "", skills: "" });
    expect(changes()).toEqual([{ ...set, text: `${HEAD}Do.\n`, fields: { tools: { all: true }, skills: [] } }]); // (a mode this window does not know stays)
    cleared();
    await press("profile:worker-model");
    await fill({ model: "a/model" });
    expect(changes()).toEqual([{ ...set, fields: { model: "a/model" } }]);
  });

  test("a second press puts what was changed over the file as it is by then, its head too", async () => {
    await open("tools/Subagents");
    await more("profile:worker");
    await press("profile:worker-edit");
    core.on("agent.profile.set", stale);
    disk.profiles[0] = { ...disk.profiles[0], hash: H("9"), text: "---\nname: worker\nx: new\n---\nTheirs\n" };
    await fill({ text: "Mine\n" });
    expect([field("text").value(), says().some((text) => text.includes("Theirs"))]).toEqual(["Mine\n", true]);
    core.on("agent.profile.set", ({ role }) => ({ role, path: "/a" }));
    cleared();
    await fill({});
    expect(changes()).toEqual([{ type: "agent.profile.set", ...WORKER, text: "---\nname: worker\nx: new\n---\nMine\n", hash: H("9") }]);
  });

  test("one is made, copied, set back, archived and deleted where it is", async () => {
    await open("tools/Subagents");
    await press("template-docs-writer-use");
    expect(field("template").value()).toBe("docs-writer");
    await fill({ role: "p" });
    await press("profile-add");
    await fill({ role: "q", description: "d", every: "some", harnesses: "codex" });
    await scope("prj_1");
    await more("profile:worker");
    await press("profile:worker-clone");
    await fill({ role: "c" });
    await press("profile:worker-reset");
    await sure();
    await more("profile:prj_1:mine");
    await press("profile:prj_1:mine-archive");
    await sure();
    await more("profile:archived:gone");
    await press("profile:archived:gone-restore");
    await press("profile:archived:gone-purge");
    await sure();
    const [here, everywhere] = [{ kind: "project", project: "prj_1" }, { kind: "everywhere" }];
    expect(changes()).toEqual([
      { type: "agent.profile.create", role: "p", scope: everywhere, template: "docs-writer", fields: { harnesses: { all: true } } }, { type: "agent.profile.create", role: "q", scope: everywhere, fields: { harnesses: { harnesses: ["codex"] }, description: "d" } },
      { type: "agent.profile.clone", from: "worker", from_scope: everywhere, role: "c", scope: here }, { type: "agent.profile.set", ...WORKER, hash: H("d"), reset: true },
      { type: "agent.profile.archive", role: "mine", scope: here, hash: H("d"), archived: true }, { type: "agent.profile.archive", role: "gone", scope: everywhere, hash: H("d"), archived: false }, { type: "agent.profile.purge", role: "gone", scope: everywhere },
    ]);
    expect([pillsOf("profile:worker"), pillsOf("profile:prj_1:mine"), pillsOf("profile:fixed")]).toEqual([["You changed it"], ["pi uses its own", "Project"], ["Yours"]]);
    await more("profile:fixed");
    expect(["edit", "model", "archive", "clone"].map((what) => off(`profile:fixed-${what}`))).toEqual([true, true, true, false]);
    // another project's own is not shown where one is chosen
    await scope("prj_2");
    expect(ids()).not.toContain("profile:prj_1:mine");
  });

  test("an agent's own is copied under a free name, and all of them only as they were shown", async () => {
    await open("tools/Subagents");
    await press("native-0-adopt");
    expect(field("role").value()).toBe("helper-two");
    await fill({});
    await press("native-1-adopt");
    expect(field("role").value()).toBe("worker-imported");
    field("role").set_value("worker");
    expect(blocked()).toBe(true);
    await fill({ role: "other" });
    const everywhere = { kind: "everywhere" };
    expect(changes()).toEqual([{ type: "agent.profile.adopt", which: { source: "/n/Helper Two.md" }, scope: everywhere, role: "helper-two", archive_source: true }, { type: "agent.profile.adopt", which: { source: "/n/worker.md" }, scope: everywhere, role: "other", archive_source: false }]);
    cleared();
    await press("native-adopt-all");
    expect(last(form(), "description")).toContain("1 subagent: Helper Two.");
    await library({ native: [...LIBRARY.native, native("agent_profile", "late")] });
    expect([blocked(), says().some((text) => text.includes("look again"))]).toEqual([true, true]);
    await fill({});
    view.dialog.close();
    await settle();
    await press("native-adopt-all");
    await fill({});
    expect(changes()).toEqual([{ type: "agent.profile.adopt", which: { all: true }, scope: everywhere, archive_source: true }]);
  });

  test("how long they may take is a whole number the core takes, and nothing before it was read", async () => {
    const save = async (key: string, text: string) => ((view.edits[key].current = text), last(named("InlineEditRow", view.edits[key])[0], "on_save")(text, cx), await settle());
    await open("tools/Subagents");
    for (const wrong of ["0", "1441", "2.5", "", "x"]) (await save("stall_minutes", wrong), expect([wrong, changes(), view.edits.stall_minutes.value()]).toEqual([wrong, [], "10"]));
    expect(toasts).toHaveLength(5);
    await save("stall_minutes", "1440");
    await save("subagent_hours", "168");
    expect(changes()).toEqual([{ type: "setting.set", setting: { name: "stall_minutes", value: 1440 } }, { type: "setting.set", setting: { name: "subagent_hours", value: 168 } }]);
    await begin({ settings: undefined });
    await open("tools/Subagents");
    expect([named("InlineEditRow"), texts().filter((text) => text === "Not read yet").length]).toEqual([[], 2]);
  });
});

describe("MCP servers, extensions and mods", () => {
  test("a server is listed, with the way to change it where it is kept; Deckhand sends nothing about it", async () => {
    await open("tools/MCP servers");
    expect([named("SettingRow", "mcp-0")[0].args[1], pillsOf("mcp-0")]).toEqual(["docs", ["stdio"]]);
    await press("mcp-claude-add");
    await press("mcp-codex-remove");
    expect([copied, changes()]).toEqual([["claude mcp add --scope user <name> -- <command>", "codex mcp remove <name>"], []]);
    await press("mcp-0-open");
    expect([changes(), view.shell.is_open()]).toEqual([[{ type: "file.open", path: "/n/docs.md" }], false]);
  });

  test("an extension is switched for every project, and a plugin's state is only said", async () => {
    await open("tools/Extensions & plugins");
    expect([pillsOf("plugin-0"), pillsOf("plugin-1"), ids().filter((id) => id.endsWith("-switch")).length]).toEqual([["On"], ["Not known"], 5]);
    last(named("Switch", "pi_ext_model_rules-switch")[0], "on_change")(false, cx);
    await settle();
    expect(changes()).toEqual([{ type: "agent.extension", harness: "pi", extension: "model-rules", on: false }]);
  });

  test("a mod is approved in Deckhand's own prompt: here it says so, and shows the way", async () => {
    await open("tools/Mods");
    expect(ids().filter((id) => /^mod:\w+$/.test(id))).toEqual(["mod:m", "mod:n", "mod:o", "mod:p"]); // (not another machine's, nor an archived one)
    const about = (id: string) => [last(named("SettingRow", id)[0], "description"), ...pillsOf(id)];
    expect([about("mod:m"), about("mod:n")]).toEqual([["1 · May use: exec · Deckhand asks you itself before this version runs.", "Needs your approval"], ["1 · May use: display", "On"]]);
    expect(ids().filter((id) => id.endsWith("-page"))).toEqual(["mod:m-page", "mod:o-page", "mod:p-page"]);
    await press("mod:n-off");
    expect([changes(), named("ConfirmModal")[0]?.args[1]]).toEqual([[], "Disable N?"]);
    await sure();
    await press("mod:m-revert");
    await sure();
    await press("mods-pause");
    await press("mods-reload");
    await press("mods-check");
    expect(changes()).toEqual([{ type: "plugin.disable", which: { plugin: "n" } }, { type: "plugin.revert", plugin: "m" }, { type: "plugin.pause_all", paused: true }, { type: "plugin.reload", which: { all: true } }, { type: "plugin.check" }]);
    expect([toasts, texts().includes("6 checked · 0 changed outside Deckhand")]).toEqual([[["A page of it is open", "warning"]], true]);
    await press("mod:m-page");
    expect([ran, view.shell.is_open()]).toEqual([["show_mods"], false]);
  });
});

test("a mod decision belongs to the displayed candidate, approval and permission", async () => {
  await open("tools/Mods");
  await press("mod:m-off");
  expect([changes(), named("ConfirmModal")[0]?.args[1]]).toEqual([[], "Reject M?"]);
  show({ plugins: mod("m", "waiting_for_review", { ...PLUGINS.m.about, package: H("2") }) });
  await settle();
  await sure();
  expect([changes(), toasts]).toEqual([[], [["M changed meanwhile. Look at it again.", "warning"]]]);
  await press("mod:m-revert");
  show({ plugins: mod("m", "waiting_for_review", { ...PLUGINS.m.about, package: H("2"), approved: H("3") }) });
  await settle();
  await sure();
  expect(changes()).toEqual([]);
  await press("mod:m-off");
  expect(named("ConfirmModal")[0].args[1]).toBe("Disable M?");
  show({ actions: { can: LOOKS } });
  await settle();
  await sure();
  expect(changes()).toEqual([]);
});

describe("what is not known, and who may", () => {
  const PLACES = TABS.tools.map((name: string) => `tools/${name}`);
  /** What does something to all there are. */
  const BULK = ["skills-trust-all", "skills-adopt-all", "native-adopt-all"];
  /** What only shows, copies or goes elsewhere. */
  const SHOWS = /(-more|-page|-(add|remove)|settings-close|settings-return)$|^(tools-clear|page-.*)$/;

  test("not read, being read, empty and filtered are each said, and nothing is offered for all of what is not known", async () => {
    const says = async (place: string, views: object) => (await begin(views), await open(place), texts().filter((text) => ["Not read yet", "Reading them…", "No skills yet.", "None yet.", "None.", "None installed.", "No mods installed."].includes(text)));
    const empty = { skills: [], profiles: [], native: [] };
    for (const [place, none] of [["Skills & prompts", "No skills yet."], ["Subagents", "None yet."], ["MCP servers", "None."], ["Extensions & plugins", "None installed."]]) {
      const at = `tools/${place}`;
      expect([place, (await says(at, { library: undefined })).includes("Not read yet"), (await says(at, { library: { ...empty, refreshing: true } })).includes("Reading them…"), await says(at, { library: { ...empty, refreshing: false } })]).toEqual([place, true, true, place === "MCP servers" ? [none, none] : [none]]);
    }
    expect([await says("tools/Mods", { plugins: undefined }), await says("tools/Mods", { plugins: {} })]).toEqual([["Not read yet"], ["No mods installed."]]);
    for (const place of ["tools/Skills & prompts", "tools/Subagents"]) {
      const shown = async (views: object) => (await begin(views), await open(place), ids().filter((id) => BULK.includes(id) && !off(id)));
      expect([(await shown({})).length > 0, await shown({ library: undefined }), await shown({ library: { ...LIBRARY, refreshing: true } })]).toEqual([true, [], []]);
    }
    // what is asked about all goes nowhere when they are read anew under it
    await begin();
    await open("tools");
    await press("skills-trust-all");
    await library({ refreshing: true });
    expect(blocked()).toBe(true);
  });

  test("a list that can't be read says why, and is not empty", async () => {
    core.on("library.tools", () => refuse("not_now", "The tools can't be read"));
    core.on("agent.profile.list", () => refuse("not_now", "No templates"));
    await open("tools");
    expect([texts().includes("The tools can't be read"), texts().includes("No prompts yet.")]).toEqual([true, false]);
    await open("tools/Subagents");
    expect(texts()).toContain("No templates");
    // nor is a form opened over what was not there to be read
    disk.skills = [];
    await open("tools/Skills & prompts");
    await more("skill:review");
    await press("skill:review-edit");
    expect([view.form, toasts.at(-1)![1]]).toEqual([null, "danger"]);
  });

  test("without a link, while a change is under way, before the core said who may, and where it says no, nothing can be changed", async () => {
    const free = () => draw().filter((one) => ["Button", "Switch"].includes(one.component) && !last(one, "disabled")).map((one) => one.args[0]).filter((id) => !SHOWS.test(id) || /^(skill|profile|mod):.*-remove$/.test(id));
    const unfold = async (place: string) => (await open(place), place.includes("Skills") ? await more("skill:review") : place.includes("Subagents") && (await more("profile:worker")));
    for (const place of PLACES.filter((place: string) => !place.includes("setups"))) {
      await begin();
      await unfold(place);
      if (!place.includes("MCP")) expect([place, free().length > 2]).toEqual([place, true]);
      setUi({ core: { state: "reconnecting" } });
      await settle();
      expect([place, "offline", free()]).toEqual([place, "offline", []]);
      setUi({ core: { state: "connected" } });
      view.sending = 1;
      expect([place, "busy", free()]).toEqual([place, "busy", []]);
      view.sending = 0;
      await begin({ actions: undefined });
      await unfold(place);
      expect([place, "unsaid", free().filter((id) => !/-open$/.test(id))]).toEqual([place, "unsaid", []]);
      await begin({ actions: { can: LOOKS } });
      await unfold(place);
      expect([place, "refused", free().filter((id) => !/-open$/.test(id))]).toEqual([place, "refused", place.includes("Mods") ? ["mods-check"] : []]);
      if (!place.includes("MCP")) expect(texts().some((text) => String(text).startsWith("Tools can be changed only at the Mac"))).toBe(true);
    }
  });

  test("what was typed outlives a lost link", async () => {
    await open("tools");
    await more("skill:review");
    await press("skill:review-edit");
    field("body").set_value("Mine");
    setUi({ core: { state: "reconnecting" } });
    await settle();
    expect([blocked(), field("body").value()]).toEqual([true, "Mine"]);
    setUi({ core: { state: "connected" } });
    await settle();
    await fill({});
    expect(changes()).toEqual([{ type: "skill.write", op: "update", body: "Mine", ...REVIEW }]);
  });
});

describe("an answer that comes late", () => {
  test("opens no form over a window that has closed Settings, or opened it anew, nor over a newer form", async () => {
    const FORMS = [["tools", "skill:review", "edit", "skill.list"], ["tools", "skill:review", "share", "skill.list"], ["tools/Subagents", "profile:worker", "edit", "agent.profile.list"]] as const;
    for (const [place, id, what, type] of FORMS) {
      for (const again of [false, true]) {
        await begin();
        await open(place);
        await more(id);
        const late = later(type, () => (type === "skill.list" ? { skills: disk.skills, native: [] } : { profiles: disk.profiles, native: [], templates: [] }));
        await press(`${id}-${what}`);
        await escape();
        if (again) await open("tools");
        await late.answer();
        expect([what, again, view.form, view.dialog.is_open()]).toEqual([what, again, null, false]);
      }
    }
    await begin();
    await open("tools");
    await more("skill:review");
    const late = later("skill.list", () => ({ skills: disk.skills, native: [] }));
    await press("skill:review-edit");
    await press("skill-add");
    await late.answer();
    expect(view.form.title).toBe("New skill");
  });

  test("what the page shows is read once when it opens, drawn when it comes, and again after a change", async () => {
    const reads = (type: string) => sent.filter((one) => one.type === type).length;
    view.page = "tools";
    setUi({ settings_open: true });
    const drawn = redrawn;
    await settle();
    expect([reads("library.tools"), reads("library.adoptions"), redrawn > drawn, ids().includes("prompts-0-open")]).toEqual([1, 1, true, true]);
    await escape();
    cleared();
    focus("settings:skills");
    await settle();
    expect([view.page, reads("library.tools")]).toEqual(["tools", 1]);
    await scope("prj_2");
    expect(sent.filter(({ type }) => type === "library.tools").at(-1)).toEqual({ type: "library.tools", place: { project: "prj_2" } });
    show({ projects: { prj_2: undefined } }); // the project of the tools goes: the library's are read
    await settle();
    expect(sent.filter(({ type }) => type === "library.tools").at(-1)).toEqual({ type: "library.tools", place: { default: true } });
  });
});

describe("the lists", () => {
  test("the tools are found by name, agent and state", async () => {
    await library({ skills: [...LIBRARY.skills.slice(0, 3), skill("two", { scope: { projects: ["prj_2"], harnesses: ["antigravity"] } })] });
    await open("tools");
    const shown = () => ids().filter((id) => /^(skill:\w+|native-skill-\d)$/.test(id));
    const cut = (state: string, harness = "", words = "") => (view.filters.state.set_value(state), view.filters.harness.set_value(harness), view.finder.set_value(words), shown());
    const own = ["native-skill-0", "native-skill-1"];
    expect(cut("all")).toEqual(["skill:review", "skill:draft", "skill:old", "skill:two", ...own]);
    expect([cut("all", "", "/s/draft"), cut("all", "", "/code/two"), cut("archived"), cut("review"), cut("local"), cut("library")]).toEqual([["skill:draft"], ["skill:two"], ["skill:old"], ["skill:review"], ["skill:two"], ["skill:review", "skill:draft"]]);
    expect([cut("all", "codex"), cut("all", "agy").includes("skill:two")]).toEqual([["skill:review", "skill:draft", "skill:old"], true]); // (Antigravity by the core's name)
    expect([cut("all", "", "zzz"), texts().includes("None that the filters leave.")]).toEqual([[], true]);
    await press("tools-clear");
    expect(shown()).toHaveLength(6);
  });

  const many = <T>(count: number, make: (i: number) => T) => Array.from({ length: count }, (_, i) => make(i));
  /** `size` of all there is: 1 is 120 skills and 100 that were removed. */
  const load = async (size = 1) => {
    const [half, full] = [60 * size, 100 * size];
    backups = many(full, (i) => backup(i, "skill"));
    await library({ skills: many(half, (i) => skill(`s${i}`)), profiles: many(half, (i) => profile(`a${i}`)), native: [...many(half, (i) => native("skill", `n${i}`)), ...many(half, (i) => native("agent_profile", `h${i}`)), ...many(full, (i) => native("mcp_server", `m${i}`)), ...many(full, (i) => native("plugin", `p${i}`))] });
  };
  /** Of each card, how many rows of a list it has. */
  const listed = () => Object.fromEntries(named("SettingsGroup").map((card) => [card.args[0], card.calls.flatMap(({ args }) => args.flat()).filter((one) => one?.drawn?.component === "SettingRow" && /(-|:\w)\d+$/.test(one.drawn.args[0])).length]));

  test("no more than a page of any is shown, more when asked, and from the start after another tab or filter", async () => {
    await load();
    await open("tools");
    expect(listed()).toMatchObject({ "Shared skills": 25, "In the agents' own folders": 25, Removed: 0 });
    for (const [place, title] of [["MCP servers", "Claude Code's MCP servers"], ["Extensions & plugins", "Plugins"], ["Subagents", "Subagents"]]) (await open(`tools/${place}`), expect([place, listed()[title]]).toEqual([place, 25]));
    await open("tools/Skills & prompts");
    const resets: [string, () => unknown][] = [["words", () => view.finder.set_value("s")], ["a project", () => scope("prj_1")], ["a tab", () => (view.turn(cx, { tab: 1 }), view.turn(cx, { tab: 0 }))], ["a page", () => (view.show("web", cx), view.show("tools", cx))]];
    for (const [name, reset] of resets) {
      await press("page-skills");
      expect([name, listed()["Shared skills"]]).toEqual([name, 50]);
      await reset();
      await settle();
      expect([name, listed()["Shared skills"]]).toEqual([name, 25]);
    }
    await press("removed-more");
    expect([listed().Removed, last(named("Button", "page-removed")[0], "label")]).toEqual([20, "Show more (80 remaining)"]);
    await press("page-removed");
    cleared();
    await press("removed-39-restore");
    expect(changes()).toEqual([{ type: "library.adoption_restore", backup: "adopt_39" }]);
  });

  test("a draw asks the window for no more, however much there is", async () => {
    const cost = async (place: string, size: number) => {
      await begin();
      await load(size);
      await open("tools/Skills & prompts");
      await scope("prj_1"); // Global tools have no project picker.
      await open(place);
      let reads = 0;
      for (const one of [view.finder, view.projectSearch, view.scope, view.filters.state, view.filters.harness]) {
        const { value } = one;
        one.value = () => (reads++, value());
      }
      view.render(cx);
      return reads;
    };
    for (const place of ["tools", "tools/MCP servers", "tools/Extensions & plugins", "tools/Subagents"]) {
      const [one, ten] = [await cost(place, 1), await cost(place, 3)];
      expect([place, ten, one < 60]).toEqual([place, one, true]);
    }
  });
});

describe("the whole page", () => {
  const SCENES: string[] = TABS.tools.map((name: string) => `tools/${name}`);
  const DETAILS = [{}, ...["review", "draft", "old", "odd"].map((id) => ({ unfolded: `skill:${id}` })), ...["worker", "prj_1:mine", "archived:gone"].map((id) => ({ unfolded: `profile:${id}` })), { unfolded: "removed" }];
  const verified = { problems: [], checks: [["bun", "test"]], digest: H("c"), state: "not_run", skill: "review", project: "prj_1" };
  const marked = () => named("Row").filter((one) => last(one, "label") === "The setting you looked for");

  test("all that is found is there to be marked, whatever the core has", async () => {
    for (const [name, views] of [["all", {}], ["nothing yet", NOTHING], ["looks only", { actions: { can: LOOKS } }]] as const) {
      await begin(views);
      await open();
      for (const one of index().filter(({ id, place }: { id: string; place: string }) => id && place.startsWith("tools"))) {
        view.go(cx, one);
        await settle();
        expect([name, one.id, marked().length]).toEqual([name, one.id, 1]);
      }
    }
  });

  test("ids are said once, a state is drawn in one place, and every icon is in the window", async () => {
    const icons = new Set<string>();
    const check = (where: string) => {
      const [drawn, said] = [draw(), ids()];
      const states = drawn.flatMap((one) => [one.args, ...one.calls.map((call) => call.args)].flat()).filter((given) => STATES.includes(given?.kind));
      expect([where, said.filter((id, i) => said.indexOf(id) !== i), states.filter((one, i) => states.indexOf(one) !== i).length]).toEqual([where, [], 0]);
      for (const one of drawn) for (const icon of one.component === "Icon" ? [one.args[0]] : one.component === "IconButton" ? [one.args[1]] : one.calls.filter(({ name }) => name === "icon").map(({ args }) => args[0])) icons.add(icon);
    };
    for (const scene of SCENES) for (const detail of DETAILS) (await open(scene), view.set(cx, { ...detail, verified: { ...verified, project: 0 } }), check(scene));
    await open("tools/Subagents");
    await more("profile:worker");
    await press("profile:worker-edit");
    check("a form over the page");
    const there = new Set(readdirSync(`${ROOT}assets/icons`).map((file) => file.replace(".svg", "")));
    expect([icons.size > 5, [...icons].filter((icon) => !there.has(icon) && !LUCIDE.has(icon))]).toEqual([true, []]);
  });
  /** Of the library's own icons (`DeckhandAssets::has_icon` has them all) those that Settings uses. */
  const LUCIDE = new Set("arrow-left blocks book-open bot copy network package undo-2 close x".split(" "));

  test("review guards: fresh trust list, single trust failure/hash, late project switch, stale scope, bulk adopt recheck, live permission revoke & BOM head", async () => {
    // 1. Trust all uses the fresh skill.list reply (including a skill not yet in views) and binds each skill's files hash
    await open("tools");
    const extra = skill("extra", { files: files({ trusted: false, hash: H("e") }) });
    disk = { ...LIBRARY, skills: [disk.skills[0], extra] };
    await press("skills-trust-all");
    expect([last(form(), "description").includes("extra"), blocked()]).toEqual([true, true]); // blocked because views haven't caught up to extra yet
    await library({ skills: [disk.skills[0], extra] });
    expect(blocked()).toBe(false);
    // Partial failure: first skill trusts, second is refused stale -> reports prior success and does not say "nothing was done"
    core.on("skill.trust", ({ which }) => ("skill" in which && which.skill === "extra" ? stale() : { trusted: ["review"], failed: [] }));
    toasts.length = 0;
    await fill({});
    expect([toasts, view.problem.includes("nothing was done"), view.problem.includes("Some changed since")]).toEqual([[["1 skill trusted", "success"]], false, true]);
    core.on("skill.trust", ({ which }) => ({ trusted: "skill" in which ? [which.skill] : ["review"], failed: [] }));
    cleared();
    await fill({});
    expect(changes()).toEqual([
      { type: "skill.trust", which: { skill: "review" }, files: H("f") },
      { type: "skill.trust", which: { skill: "extra" }, files: H("e") },
    ]);
    // Missing files.hash disables single trust and refuses bulk trust
    await library({ skills: [skill("nohash", { files: files({ trusted: false, hash: undefined }) })] });
    await more("skill:nohash");
    expect(off("skill:nohash-trust")).toBe(true);
    // Single trust reports per-skill failed array
    await library({ skills: [LIBRARY.skills[0]] });
    await more("skill:review");
    core.on("skill.trust", () => ({ trusted: [], failed: [{ skill: "review", why: "changed" }] }));
    toasts.length = 0;
    await press("skill:review-trust");
    expect(toasts).toEqual([["Not trusted: review (changed)", "danger"]]);

    // 2. Late edit read after switching projects sends the displayed project (prj_2), not the old one (prj_1)
    await begin();
    await open("tools");
    await scope("prj_1");
    await more("skill:review");
    const reading = later("skill.list", () => ({ skills: [{ ...disk.skills[0], scope: { all: true } }], native: [] }));
    await press("skill:review-share");
    await scope("prj_2");
    await reading.answer();
    cleared();
    await fill({ access: "here" });
    expect(changes()).toEqual([{ type: "skill.scope", skill: "review", scope: { projects: ["prj_2"] }, version: 3, hash: H("a") }]);

    // 3. Stale scope recovery preserves concurrent project restrictions when only harnesses were edited, and shows scope summary
    await begin();
    await open("tools");
    await more("skill:review");
    disk = { ...LIBRARY, skills: [{ ...disk.skills[0], scope: { all: true } }] };
    await press("skill:review-share");
    core.on("skill.scope", stale);
    disk = { ...LIBRARY, skills: [{ ...disk.skills[0], version: 9, hash: H("9"), scope: { projects: ["prj_2"] } }] };
    await fill({ every: "some", harnesses: "claude" });
    expect([says().some((t) => t.includes("Projects: Two")), blocked()]).toEqual([true, false]);
    core.on("skill.scope", ({ skill }) => ({ skill, version: 10, status: "active", ...change() }));
    cleared();
    await fill({});
    expect(changes()).toEqual([{ type: "skill.scope", skill: "review", scope: { projects: ["prj_2"], harnesses: ["claude"] }, version: 9, hash: H("9") }]);

    // 4. Bulk adoptSkills rechecks loading & membership; bulk adoptProfile reads fresh agent.profile.list & seals can_archive
    await begin();
    await open("tools");
    await press("skills-adopt-all");
    expect(blocked()).toBe(false);
    await library({ refreshing: true });
    expect(blocked()).toBe(true);
    await library({ refreshing: false });
    expect(blocked()).toBe(false);
    view.dialog.close();
    await open("tools/Subagents");
    core.on("agent.profile.list", () => refuse("not_now", "Subagents offline"));
    await press("native-adopt-all");
    expect(view.form).toBeNull();
    const extraNative = native("agent_profile", "Helper Three");
    core.on("agent.profile.list", () => ({ profiles: LIBRARY.profiles, native: [...LIBRARY.native.filter((n) => n.kind === "agent_profile"), extraNative], templates: [] }));
    await press("native-adopt-all");
    expect([last(form(), "description").includes("Helper Three"), blocked()]).toEqual([true, true]);
    await library({ native: [...LIBRARY.native, extraNative] });
    expect(blocked()).toBe(false);
    await library({ native: [...LIBRARY.native, extraNative].map((n) => (n.kind === "agent_profile" ? { ...n, can_archive: !n.can_archive } : n)) });
    expect(blocked()).toBe(true);

    // 5. Open form blocks submit if actions.can removes the command's permission
    await begin();
    await open("tools");
    await press("skills-trust-all");
    expect(blocked()).toBe(false);
    show({ actions: { can: [...LOOKS, ...CAN.filter((c) => c !== "skill.trust")] } });
    await settle();
    expect(blocked()).toBe(true);
    cleared();
    await fill({});
    expect(changes()).toEqual([]);

    // 6. Profile editor preserves front-matter with BOM, trailing spaces, and closing fence at EOF
    await begin();
    await open("tools/Subagents");
    await more("profile:worker");
    const bomText = "\uFEFF---  \nmode: read-only\ncustom_key: keep-me\n--- \nOld prompt";
    core.on("agent.profile.list", () => ({ profiles: [{ ...LIBRARY.profiles[0], text: bomText }], native: [], templates: [] }));
    await press("profile:worker-edit");
    expect(field("text").value()).toBe("Old prompt");
    cleared();
    await fill({ text: "New prompt" });
    expect(changes()).toEqual([{ type: "agent.profile.set", role: "worker", scope: { kind: "everywhere" }, text: "\uFEFF---  \nmode: read-only\ncustom_key: keep-me\n--- \nNew prompt", hash: H("d") }]);
    const eofFence = "\uFEFF---\nmode: read-only\n---";
    core.on("agent.profile.list", () => ({ profiles: [{ ...LIBRARY.profiles[0], text: eofFence }], native: [], templates: [] }));
    await press("profile:worker-edit");
    expect(field("text").value()).toBe("");
    cleared();
    await fill({ text: "Work" });
    expect(changes()).toEqual([{ type: "agent.profile.set", role: "worker", scope: { kind: "everywhere" }, text: "\uFEFF---\nmode: read-only\n---\nWork", hash: H("d") }]);
  });

  /** All that can be pressed in a part sends just these, and each is a command that the core takes. (The setups: settings_library.test.ts.) */
  const presses = async (part: string, sends: string[]) => {
    const [types, seen] = [new Set<string>(), new Set<string>()];
    const given: Record<string, (one: Drawn) => unknown[]> = { on_click: () => [{}, cx], on_change: (one) => [one.component === "Select" ? one.args[0].options.at(-1).value : true, cx], on_save: () => ["5", cx] };
    const handlers = () => {
      const drawn = draw(), rail = new Set(drawn.find(({ component }) => component === "ListDetailShell")!.calls.filter(({ name }) => name === "row").flatMap(({ args }) => all(args[0])));
      return drawn.filter((one) => !rail.has(one) && !last(one, "disabled")).flatMap((one) => one.calls.filter(({ name }) => given[name]).map(({ name, args }) => ({ key: `${one.args[0]?.kind ?? one.args[0]} ${name}`, press: () => args[0](...given[name](one)) })));
    };
    const mine = ({ unfolded = "" }: { unfolded?: string }) => !unfolded || (part === "Subagents" ? unfolded.startsWith("profile") : part.startsWith("Skills") && !unfolded.startsWith("profile"));
    for (const detail of DETAILS.filter(mine)) {
      const reset = async () => (await begin(), await open(`tools/${part}`), ["Skills & prompts", "Subagents"].includes(part) && (await scope("prj_1")), view.set(cx, { ...detail, verified }), cleared());
      await reset();
      const fresh = handlers().map(({ key }, i) => [key, i] as const).filter(([key]) => !seen.has(key) && seen.add(key));
      for (const [key, i] of fresh) {
        await reset();
        expect([key, typeof handlers()[i].press()?.then]).toEqual([key, "undefined"]); // the runtime takes no promise from a callback
        await settle(); // (fails for a command that the protocol doesn't have)
        if (view.sure.is_open()) await sure();
        if (view.form) {
          for (const { optional, state, kind } of view.form.fields) if (!optional && kind !== "many" && !state.value()) state.set_value("x");
          for (const [name, value] of [["description", "Another"], ["access", "all"], ["model", "a/model"]]) if (view.form.fields.some((one: { key: string }) => one.key === name)) field(name).set_value(value);
          expect([key, view.missing()]).toEqual([key, ""]);
          await fill({});
        }
        for (const { type } of changes()) types.add(type);
      }
    }
    expect([[...types].sort(), old]).toEqual([[...sends].sort(), []]);
  };
  const those = (area: string) => CAN.filter((type) => type.startsWith(area));
  test("whatever is pressed is a command that the core takes: Skills & prompts", () => presses("Skills & prompts", [...those("skill."), "library.prompt_create", "library.adoption_restore", "library.adoption_purge", "file.open"]));
  test("whatever is pressed is a command that the core takes: MCP servers", () => presses("MCP servers", ["file.open"]));
  test("whatever is pressed is a command that the core takes: Extensions & plugins", () => presses("Extensions & plugins", ["agent.extension"]));
  test("whatever is pressed is a command that the core takes: Subagents", () => presses("Subagents", [...those("agent.profile."), "setting.set"]));
  test("whatever is pressed is a command that the core takes: Mods", () => presses("Mods", [...those("plugin."), "plugin.check"]));
});

test("no file of Settings reads the old core or sends it anything, but for what the window itself does", () => {
  const panel = `${ROOT}panels/settings`;
  const own = Object.keys(WINDOW_ANSWERS);
  const never = new Set([...readFileSync(`${ROOT}lib/store.d.ts`, "utf8").match(/export type NeverFromAPanel =([^;]*);/)![1].matchAll(/"([^"]+)"/g)].map(([, name]) => name));
  for (const file of readdirSync(panel).filter((name) => name.endsWith(".js"))) {
    const code = readFileSync(`${panel}/${file}`, "utf8").replace(/\/\*[^]*?\*\/|^\s*\/\/.*$/gm, "");
    const types = [...code.matchAll(/\btype:\s*"([\w.]+)"/g)].map(([, type]) => type);
    expect([file, types.filter((type) => !type.includes(".") && !own.includes(type) && type !== "wait" && type !== "quit")]).toEqual([file, []]);
    expect([file, types.filter((type) => never.has(type))]).toEqual([file, []]);
    expect([file, code.match(/\bv\.s\b|\bs\.(settings|atlas|sessions|workspaces|navigation|status|tools)\b|can_manage_tools/g)]).toEqual([file, null]);
  }
});
