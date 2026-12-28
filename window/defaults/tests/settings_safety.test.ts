// Settings: permissions, approvals, grants and the way back. (What draws them: settings_core.ts.)
import { beforeEach, describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import type { UndoReply, GrantRow, AgentRole, Level, Place, Policy, PolicyChange, SettingRef } from "../../../schema/v2/protocol.gen.js";
import { all, type Drawn, last, ROOT, STATES } from "./load";
import { changes as asked, core, cx, draw, escape, field, fill, flip, LATER, model, named, open, presetOf, press, ran, refuse, SEEN, settle, setUi, show, start, sure, SWITCHES, toasts, view } from "./settings_core";
const { index, TABS } = model;

/** The presets as the core has them: Rust writes them down for the proofs. */
const DIAL = JSON.parse(readFileSync(`${ROOT}../../schema/smt/safety_dial.json`, "utf8"));
const LEVELS: Level[] = DIAL.scales.level, ROLES: AgentRole[] = DIAL.scales.role;
const preset = (level: Level): Policy => ({ level, ...structuredClone({ roles: DIAL.presets[level].roles, scripts: DIAL.presets[level].scripts }) });
const nameOf = (policy: Policy, role: AgentRole) => LEVELS.find((level) => Bun.deepEquals(preset(level).roles[role], policy.roles[role])) ?? "custom";
/** What the core makes of a policy with these choices, in their order. */
function having(policy: Policy, ...choices: any[]): Policy {
  let now = structuredClone(policy);
  for (const { kind, role, capability, act, control, reach, decision, preset: to } of choices) {
    if (kind === "preset" && role) now.roles[role] = preset(to).roles[role];
    else if (kind === "preset") now = preset(to);
    else if (kind === "script") now.scripts.acts[act] = decision;
    else if (kind === "capability") now.roles[role].capabilities[capability] = decision;
    else if (kind === "act") now.roles[role].acts[act] = decision;
    else Object.assign(now.roles[role], control ? { control } : { reach });
  }
  return now;
}
const names = (policy: Policy) => Object.fromEntries(ROLES.map((role) => [role, nameOf(policy, role)]));
type Set = { everywhere?: Policy; projects?: Record<string, PolicyChange[]>; unread?: Place[]; approvals?: object[] };
/** The settings with what the user chose, as the core shows it at its own window. */
const chose = ({ everywhere = preset("balanced"), projects = {}, unread = [], approvals = [] }: Set) => ({
  settings: {
    ...SEEN.settings,
    settings: [...SEEN.settings!.settings, { name: "close_confirm", value: { kind: "agent", rule: "always", harness: "antigravity" } }],
    policy: {
      level: everywhere.level, names: names(everywhere), unread,
      within: Object.entries(projects).map(([project, choices]) => [project, having(everywhere, ...choices)] as const).map(([project, policy]) => ({ project, level: policy.level, names: names(policy), policy })),
      set: { everywhere, projects: Object.entries(projects).map(([project, changes]) => ({ project, changes })), unread, approvals, next_approval: 9 },
    },
  },
});

const GRANT: GrantRow = { grant: "grant_7", harness: "antigravity", profile: "default", actions: ["skill", "theme"], targets: ["project:prj_1", "file:/etc/a:b", "project:prj_99"], lasts: "until_revoked", state: "active", created: 1000, last_used: 5000 };
const PAUSED: GrantRow = { ...GRANT, grant: "grant_8", harness: "codex", actions: ["skill"], targets: ["project:prj_2"], lasts: "session", state: "paused" };
const GROUPS = [{ group: "chg_9", grant: "grant_7", target: "skill:review", opened: 1000, last: 4000, changes: 2, state: "closed" }, { group: "chg_8", grant: "grant_3", target: "skill:old", opened: 1000, last: 4000, changes: 1, state: "undone" }];
const change = (id: number, more: object = {}) => ({ change: `chg_${id}`, kind: "skill", action: "update", state: "active", path: "review", at: 3000, undoable: true, by: { kind: "agent", agent: "agt_1", role: "atlas" }, summary: `Changed ${id}`, ...more });
const APPROVALS = [{ id: 3, project: "prj_1", text: "merge and push without asking", granted_at: 1000 }, { id: 4, project: "prj_99", text: "delete old branches", granted_at: 1000, role: "job" }];
let grants: any, ledger: any;

async function begin(views: object = chose({})) {
  await start(views);
  [grants, ledger] = [{ grants: [GRANT, PAUSED], groups: GROUPS }, { changes: [change(40), change(39, { undoable: false }), change(38, { by: undefined, summary: undefined })] }];
  core.on("grant.list", () => grants);
  core.on("ledger.list", () => ledger);
  core.on("grant.create", () => ({ grant: "grant_10" }));
  for (const undoes of ["grant.undo_group", "ledger.undo"] as const) core.on(undoes, () => ({ undone: ["chg_9"], skipped: [] }));
}
beforeEach(() => begin());

const changes = () => asked().filter(({ type }) => !["grant.list", "ledger.list"].includes(type));
const EVERY: Place = { default: true };
const set = (change: object, place: object = EVERY) => ({ type: "policy.set", change, place });
const ids = () => draw().filter((one) => ["Button", "IconButton", "Switch", "SegmentedControl", "Tabs", "SettingRow"].includes(one.component)).map((one) => one.args[0]);
const texts = () => named("Text").map(({ args }) => args[0]);
const pills = () => named("StatusPill").map(({ args }) => args[1]);
const hint = (id: string) => last(named("SettingRow", id)[0], "description");
const label = (id: string) => named("SettingRow", id)[0]?.args[1];
const inRow = (id: string) => all(named("SettingRow", id)[0].args[2]);
const disabled = (id: string) => last(named("Button", id)[0], "disabled");
const choose = async (id: string, words: string) => {
  const [control] = named("SegmentedControl", id);
  last(control, "on_select")(control.args[1].indexOf(words), cx);
  await settle();
};
const now = (id: string) => (([one]) => one.args[1][last(one, "index")])(named("SegmentedControl", id));
const cards = () => named("Row").filter((one) => last(one, "label")?.endsWith(" permission level"));
const lit = () => cards().filter((one) => last(one, "selected")).map((one) => last(one, "label"));
const card = async (words: string) => (last(cards().find((one) => last(one, "label") === `${words} permission level`), "on_click")({}, cx), await settle());
const question = () => named("ConfirmModal")[0]?.args as [unknown, string, string];
const no = async () => (view.sure.close(), await settle());
const does = async (page: string, act: () => Promise<unknown>, ...commands: object[]) => (await open(page), await act(), expect(changes()).toEqual(commands));
/** Shows the permissions of a project. */
const ruled = async (project: string) => (await open("safety"), await press(`policy-${project}-show`));
const marked = () => named("Row").filter((one) => last(one, "label") === "The setting you looked for");
const NOTHING = { ...Object.fromEntries(Object.keys(SEEN).map((name) => [name, undefined])) };

/** Choices of the user's own: two of Atlas's, a whole preset for jobs, one of scripts. */
const OWN = having(preset("balanced"), { kind: "act", role: "atlas", act: "delete", decision: "allow" }, { kind: "capability", role: "atlas", capability: "files", decision: "ask" }, { kind: "preset", preset: "free", role: "job" }, { kind: "script", act: "quit", decision: "deny" });

describe("the presets", () => {
  test("are the core's own", () => {
    for (const level of LEVELS) expect([level, presetOf(level)]).toEqual([level, preset(level)]);
  });

  test("safety: one level is the core's own command, which takes back the confirmations' own rules too", async () => {
    for (const level of LEVELS) {
      await open("safety");
      await card(level[0].toUpperCase() + level.slice(1)); // also the one that is on: it takes back what was set otherwise since
      expect([level, view.sure.is_open(), changes()]).toEqual([level, true, []]); // asked first
      await no();
      expect(changes()).toEqual([]);
      await card(level[0].toUpperCase() + level.slice(1));
      await sure();
      expect(changes()).toEqual([set({ kind: "preset", preset: level })]);
    }
  });

  test("the choices that one would take away are named before, each that is another then, and no other", async () => {
    await begin(chose({ everywhere: OWN, projects: { prj_1: [{ kind: "reach", role: "atlas", reach: "all_local" }] } }));
    await open("safety");
    const lost = () => question()[2].match(/These choices of yours are lost: (.*?)\.(?: |$)|None of your own choices is lost\./)?.[1] ?? "none";
    await card("Balanced");
    expect(lost()).toBe("Atlas (Files: Ask, Delete: Allow); Jobs (Free); Scripts (Quit Deckhand: Deny)");
    expect(question()[2]).toContain("Projects with choices of their own keep those.");
    await no();
    await card("Free"); // deleting is allowed there too, and jobs have that already
    expect([lost(), question()[2].includes("may delete for good")]).toEqual(["Atlas (Files: Ask); Scripts (Quit Deckhand: Deny)", true]);
    await no();
    // for one role, only what is its own
    await press("atlas-preset-strict");
    expect([question()[1], lost()]).toEqual(["Strict for Atlas?", "Atlas (Files: Ask, Delete: Allow)"]);
    await sure();
    expect(changes()).toEqual([set({ kind: "preset", preset: "strict", role: "atlas" })]);
    await press("tab_agent-preset-free");
    expect(lost()).toBe("none");
    await no();
    // in a project also what holds there from every project, but nothing of scripts: they belong to none
    await ruled("prj_1");
    await card("Balanced");
    expect([question()[1], lost()]).toEqual(["Balanced for all agents in One?", "Atlas (Reach: This Mac, Files: Ask, Delete: Allow); Jobs (Free)"]);
    await sure();
    expect(changes()).toEqual([set({ kind: "preset", preset: "balanced" }, { project: "prj_1" })]);
    // an explicit project override that happens to match the base preset is still reported when choosing another preset
    await begin(chose({ everywhere: having(preset("balanced"), { kind: "act", role: "atlas", act: "delete", decision: "allow" }), projects: { prj_1: [{ kind: "act", role: "atlas", act: "delete", decision: "ask" }] } }));
    await ruled("prj_1");
    await card("Free");
    expect(lost()).toBe("Atlas (Delete: Ask)");
    // if policy changes while the confirmation stays open, the loss list reflects current state
    show(chose({ everywhere: preset("free"), projects: { prj_1: [] } }));
    await settle();
    expect(lost()).toBe("none");
    await no();
  });

  test("Custom is what was chosen and no fourth of them, and Sandboxed is nowhere", async () => {
    await begin(chose({ everywhere: preset("strict") }));
    await open("safety");
    expect([lit(), cards().length, texts().some((text) => /^Custom/.test(text))]).toEqual([["Strict permission level"], 3, false]);
    show(chose({ everywhere: OWN }));
    await settle();
    expect([lit(), cards().map((one) => last(one, "label"))]).toEqual([[], LEVELS.map((level) => `${level[0].toUpperCase()}${level.slice(1)} permission level`)]);
    expect(texts().find((text) => /^Custom/.test(text))).toStartWith("Custom: 8 choices of yours differ from Balanced.");
    expect(ROLES.map((role) => inRow(`${role}-preset`).find(({ component }) => component === "StatusPill")!.args[1])).toEqual(["Custom", "Balanced", "Free"]);
    for (const tab of TABS.safety) {
      await open(`safety/${tab}`);
      if (tab === "Permissions") for (const id of [...ROLES.map((role) => `${role}-lists`), "scripts"]) (view.set(cx, { unfolded: id }), expect(JSON.stringify(draw().map(({ args }) => args.filter((arg) => typeof arg !== "object" || Array.isArray(arg)))).toLowerCase()).not.toContain("sandbox"));
      expect(named("Button").map((one) => last(one, "label"))).not.toContain("Custom");
      expect(named("SegmentedControl").flatMap(({ args }) => args[1])).not.toContain("Custom");
    }
  });
});

describe("what is changed", () => {
  test("reach, control, each area and each kind of change of each role, everywhere and in a project", async () => {
    for (const [project, place] of [["", EVERY], ["prj_2", { project: "prj_2" }]] as const) {
      await begin();
      if (project) await ruled(project);
      else await open("safety");
      for (const role of ROLES) {
        view.set(cx, { unfolded: `${role}-lists` });
        const own = preset("balanced").roles[role]!;
        const seen = { control: now(`${role}-control-pick`), reach: now(`${role}-reach-pick`), files: now(`${role}-area-files-pick`), quit: now(`${role}-act-quit-pick`), services: now(`${role}-area-services-pick`) };
        expect(seen).toEqual({ control: { deckhand: "Deckhand itself", own_work: "Its own work", workspace: "Your workspace" }[own.control], reach: { paired_machines: "Your machines", linked_projects: "Linked projects", all_local: "This Mac" }[own.reach as "all_local"], files: "Allow", quit: "Ask", services: role === "job" ? "Deny" : "Allow" });
        asked().length = 0;
        await choose(`${role}-reach-pick`, "Its session");
        await choose(`${role}-reach-pick`, seen.reach); // it is that already
        await choose(`${role}-control-pick`, role === "tab_agent" ? "Your workspace" : "Its own work");
        for (const [capability, was] of Object.entries(own.capabilities)) await choose(`${role}-area-${capability}-pick`, was === "ask" ? "Deny" : "Ask");
        for (const [act, was] of Object.entries(own.acts)) await choose(`${role}-act-${act}-pick`, was === "deny" ? "Ask" : "Deny");
        const mine = changes().filter(({ change }) => change.role === role);
        expect(mine).toEqual([
          set({ kind: "reach", role, reach: "own_session" }, place), set({ kind: "control", role, control: role === "tab_agent" ? "workspace" : "own_work" }, place),
          ...Object.entries(own.capabilities).map(([capability, was]) => set({ kind: "capability", role, capability, decision: was === "ask" ? "deny" : "ask" }, place)),
          ...Object.entries(own.acts).map(([act, was]) => set({ kind: "act", role, act, decision: was === "deny" ? "ask" : "deny" }, place)),
        ]);
      }
    }
  });

  test("scripts belong to no project, and the token is only copied", async () => {
    await open("safety");
    await press("scripts-show");
    await choose("script-act-delete-pick", "Allow");
    await press("control-token-copy");
    expect([changes(), toasts]).toEqual([[set({ kind: "script", act: "delete", decision: "allow" }), { type: "token.copy_control" }], [["Copied", "success"]]]);
    // copying the control token alone does not wipe an existing undo target
    core.on("agent.configure", () => (show({ atlas: { last_change: "chg_41" } }), { change: "chg_41" }));
    view.do(cx, { type: "agent.configure", harness: "pi", set: { kind: "flags" }, place: EVERY });
    await settle();
    expect([view.undoable, view.lastChange]).toEqual([true, "chg_41"]);
    await press("control-token-copy");
    expect([view.undoable, view.lastChange]).toEqual([true, "chg_41"]);
    await ruled("prj_1");
    expect(ids().filter((id) => /script|token/.test(id))).toEqual([]);
  });

  test("a project's own choices are listed by name, and given back only after they were said", async () => {
    await begin(chose({ projects: { prj_2: [{ kind: "preset", preset: "free", role: "job" }, { kind: "act", role: "atlas", act: "delete", decision: "deny" }], prj_99: [{ kind: "preset", preset: "strict" }] } }));
    await open("safety");
    const listed = () => named("SettingRow").filter(({ args }) => /^policy-prj/.test(args[0])).map((one) => [one.args[1], last(one, "description")]);
    expect(listed()).toEqual([["Two", "Jobs · Free; Atlas · Delete: Deny"], ["A project that is gone", "Strict"], ["One", "Follows every project."]]);
    expect(ids().filter((id) => /^policy-.*-(show|follow)$/.test(id))).toEqual(["policy-prj_2-follow", "policy-prj_2-show", "policy-prj_99-follow", "policy-prj_1-show"]);
    await press("policy-prj_2-follow");
    expect([question()[2], changes()]).toEqual(["These choices of yours are lost: Jobs · Free; Atlas · Delete: Deny.", []]);
    await sure();
    expect(changes()).toEqual([set({ kind: "follow" }, { project: "prj_2" })]);
    // what holds there is shown, not what holds everywhere
    await press("policy-prj_2-show");
    view.set(cx, { unfolded: "atlas-lists" });
    expect([label("policy-place"), now("atlas-act-delete-pick"), lit()]).toEqual(["Only in Two", "Deny", []]);
    // and one that goes meanwhile has nothing to choose any more, rather than every project's
    show({ projects: { prj_2: undefined } });
    await settle();
    expect([named("SegmentedControl"), cards(), ids().filter((id) => /preset|follow/.test(id)), changes().length]).toEqual([[], [], [], 1]);
    await press("policy-back");
    expect([view.ruled, lit()]).toEqual(["", ["Balanced permission level"]]);
  });

  test("what couldn't be read is said, as no default, and nobody can say what a preset takes there", async () => {
    const strictest = { ...preset("strict"), roles: Object.fromEntries(ROLES.map((role) => [role, { control: "own_work", reach: "own_session", capabilities: Object.fromEntries(Object.keys(preset("free").roles.atlas!.capabilities).map((id) => [id, "ask"])), acts: Object.fromEntries(Object.keys(preset("free").roles.atlas!.acts).map((id) => [id, "ask"])) }])) } as Policy;
    await begin(chose({ everywhere: strictest, unread: [EVERY, { project: "prj_1" }] }));
    await open("safety");
    expect([named("SettingsGroup", "Could not be read").length, label("unread-every"), label("unread-prj_1"), lit(), texts().some((text) => /^Custom/.test(text))]).toEqual([1, "Every project", "One", [], false]);
    expect([pills().filter((words) => words === "Could not be read").length, pills().includes("Custom")]).toEqual([3, false]);
    expect(ids()).not.toContain("policy-prj_1"); // nor is it one that follows every project
    await card("Balanced");
    expect(question()[2]).toContain("could not be read, so nobody can say what is lost");
    await sure();
    await press("unread-prj_1-follow");
    expect(question()[2]).toContain("could not be read");
    await sure();
    expect(changes()).toEqual([set({ kind: "preset", preset: "balanced" }), set({ kind: "follow" }, { project: "prj_1" })]);
    await press("unread-prj_1-show");
    expect([view.ruled, lit()]).toEqual(["prj_1", []]);
    // read everywhere, it isn't said
    await begin();
    await open("safety");
    expect(named("SettingsGroup", "Could not be read")).toEqual([]);
  });

  test("a standing approval is an instruction and no wall, for one project and one role or all, and one press takes it back", async () => {
    await begin(chose({ approvals: APPROVALS }));
    await open("safety/Approvals");
    expect(texts().find((text) => text.includes("git push"))).toContain("an instruction to agents, not a wall: it gives them no permission and holds nothing back");
    expect([label("approval-3"), hint("approval-3").split(" · ").slice(0, 2), hint("approval-4").split(" · ").slice(0, 2)]).toEqual(["merge and push without asking", ["One", "Every agent"], ["A project that is gone", "Jobs"]]);
    expect(hint("approval-3")).toContain(new Date(1000).toLocaleString());
    await press("approval-4-revoke");
    expect(changes()).toEqual([{ type: "standing_approval.revoke", approval: 4 }]);
    const add = (more: object) => ({ type: "standing_approval.add", project: "prj_1", text: "push", ...more });
    await does("safety/Approvals", async () => (await press("approval-add"), expect(view.form.description).toContain("not a wall"), await fill({ text: " push " })), add({ which: { all: true } }));
    await does("safety/Approvals", async () => (await press("approval-add"), await fill({ text: "push", role: "tab_agent", project: "prj_2" })), add({ project: "prj_2", which: { role: "tab_agent" } }));
    await press("approval-add");
    field("text").set_value("é".repeat(201));
    expect(view.missing()).toContain("At most 200 characters");
    show({ projects: { prj_1: undefined } });
    await settle();
    await fill({ text: "push" });
    expect([view.missing(), changes().length]).toEqual(["That project is gone: choose another.", 1]);
  });

  test("whether closing a tab asks, for each kind of tab and for one harness", async () => {
    await open("safety/Approvals");
    expect(ids().filter((id) => /^close-/.test(id))).toEqual(["close-shell", "close-shell-rule", "close-agent-antigravity", "close-agent-antigravity-rule"]);
    expect([now("close-shell-rule"), now("close-agent-antigravity-rule"), label("close-agent-antigravity")]).toEqual(["When it runs", "Always", "Agent · Antigravity"]);
    await choose("close-shell-rule", "Always");
    await choose("close-agent-antigravity-rule", "Never");
    const rule = (value: object) => ({ type: "setting.set", setting: { name: "close_confirm", value } });
    expect(changes()).toEqual([rule({ kind: "shell", rule: "always" }), rule({ kind: "agent", rule: "never", harness: "antigravity" })]);
  });
});

describe("agent access", () => {
  test("a grant is for the project on screen until another is chosen, and for none when that goes", async () => {
    show({
      sessions: { ses_1: { ...SEEN.sessions!.ses_1, project: "prj_2" } },
      projects: {
        prj_1: { ...SEEN.projects!.prj_1, name: "Same", folder: "/w/first" },
        prj_2: { ...SEEN.projects!.prj_2, name: "Same", folder: "/w/second" },
      },
    });
    await open("safety/Agent access");
    await press("grant-add");
    expect(view.form.fields.find((one: any) => one.key === "project").options).toEqual([["", "Choose a project…"], ["prj_1", "Same · /w/first"], ["prj_2", "Same · /w/second"]]);
    expect([field("project").value(), view.missing()]).toEqual(["prj_2", "It may change: tick one or more."]); // not the first there is
    field("actions").set_value("skill\nmemory");
    field("targets").set_value("project:prj_2");
    expect(view.missing()).toBe("Choose the project above; list only named items here, such as skill:tidy.");
    field("targets").set_value("skill:tidy, project:prj_1");
    expect(view.missing()).toBe("Choose the project above; list only named items here, such as skill:tidy.");
    field("targets").set_value("tidy");
    expect(view.missing()).toBe("Each target is kind:name, such as skill:tidy.");
    field("targets").set_value("skill:tidy, memory:notes");
    field("harness").set_value("copilot");
    expect(last(named("FormModal", view.dialog)[0], "footer_action").drawn.args[0]).toBe("Copilot · Same · prj_2");
    field("harness").set_value("pi");
    show({ projects: { prj_2: undefined } });
    await settle();
    await fill({});
    expect([view.missing(), changes()]).toEqual(["That project is gone: choose another.", []]);
    await fill({ project: "prj_1" });
    expect(changes()).toEqual([{ type: "grant.create", harness: "pi", profile: "default", actions: ["skill", "memory"], targets: ["project:prj_1", "skill:tidy", "memory:notes"], lasts: "until_revoked" }]);
    expect(view.dialog.is_open()).toBe(false);
    await does("safety/Agent access", async () => (await press("grant-add"), await fill({ harness: "antigravity", project: "prj_1", actions: "theme", targets: "theme:midnight", lasts: "once" })), { type: "grant.create", harness: "antigravity", profile: "default", actions: ["theme"], targets: ["project:prj_1", "theme:midnight"], lasts: "once" });
  });

  test("what an agent may change is named, as the core names it", async () => {
    await open("safety/Agent access");
    expect([label("grant-0"), hint("grant-0")]).toEqual(["Antigravity · default", `Skills, Themes · One, File /etc/a:b, Project prj_99 · Until you revoke it · Used ${new Date(5000).toLocaleString()}`]);
    expect([label("saves-0"), hint("saves-0")]).toEqual(["Skill review", `Antigravity · default · 2 saves · ${new Date(4000).toLocaleString()}`]); // of the grant whose they are
    expect(hint("saves-1")).toStartWith("Access that has ended · 1 save");
    expect(JSON.stringify(draw().map(({ args }) => args.filter((arg) => typeof arg === "string")))).not.toContain("undefined");
  });

  test("a grant is paused, resumed, narrowed and revoked, and what was done with it is undone", async () => {
    const page = "safety/Agent access";
    await does(page, () => press("grant-0-pause"), { type: "grant.pause", grant: "grant_7" });
    await does(page, () => press("grant-1-resume"), { type: "grant.resume", grant: "grant_8" });
    await does(page, () => press("grant-0-revoke"), { type: "grant.revoke", grant: "grant_7" });
    await does(page, async () => (await press("grant-0-narrow"), await press("grant-0-less-theme")), { type: "grant.narrow", grant: "grant_7", actions: ["skill"] });
    expect(ids().filter((id) => /^grant-\d-(pause|resume|narrow)$/.test(id))).toEqual(["grant-0-narrow", "grant-0-pause", "grant-1-resume"]); // one with one thing left has nothing to narrow
    await does(page, () => press("saves-0-undo"), { type: "grant.undo_group", group: "chg_9" });
    expect([toasts, ids().includes("saves-1-undo")]).toEqual([[["Undone", "success"]], false]);
    // it is read again, and one that has ended can only be looked at
    grants = { grants: [{ ...GRANT, state: "suspended" }, { ...PAUSED, state: "revoked" }], groups: [{ ...GROUPS[0], state: "conflict" }], propose_only: "On Strict they only propose." };
    await press("grant-0-revoke");
    expect([pills(), ids().filter((id) => /^grant-\d-(pause|resume|revoke)$/.test(id)), texts().some((text) => text.includes("On Strict they only propose."))]).toEqual([["Stopped: too many undone", "Revoked", "Changed since"], ["grant-0-resume", "grant-0-revoke"], true]);
  });

  test("an undo that did nothing, or only some, says so, and that it stopped the agent's access", async () => {
    const hash = "0".repeat(64);
    for (const [reply, said] of [
      [{ undone: [], skipped: [], conflict: { target: "review", why: "It differs.", before: hash, by_agent: hash, now: hash } }, [["Nothing was undone: review was changed again since.", "warning"]]],
      [{ undone: [], skipped: [] }, [["Nothing was undone: it was changed again since.", "warning"]]],
      [{ undone: ["chg_9"], skipped: ["theme"], suspended: "grant_7" }, [["Undone, but for theme", "warning"], ["That agent's access is stopped: too many of its changes were undone.", "warning"]]],
    ] as const) {
      core.on("grant.undo_group", () => reply as UndoReply);
      await open("safety/Agent access");
      await press("saves-0-undo");
      expect(toasts).toEqual(said);
    }
  });

  test("not read yet, not readable and none are three things", async () => {
    const said = () => texts().filter((text) => /^(Not read yet|Could not be read|No agent has|No other change)/.test(text));
    for (const [tab, none] of [["Agent access", "No agent has been given access."], ["Undo history", "No other change can be undone."]] as const) {
      const [type, empty] = tab === "Agent access" ? (["grant.list", { grants: [], groups: [] }] as const) : (["ledger.list", { changes: [] }] as const);
      core.on("grant.list", () => LATER);
      core.on("ledger.list", () => LATER);
      await open(`safety/${tab}`);
      expect([tab, said()]).toEqual([tab, ["Not read yet"]]);
      if (type === "grant.list") expect(disabled("grant-add")).toBe(true);
      core.runningAll(type).forEach((id) => core.finish(id, empty));
      await settle();
      expect([tab, said()]).toEqual([tab, [none]]);
      core.on(type, () => refuse("busy", "The disk is slow."));
      view.refresh();
      await settle();
      expect([tab, said()]).toEqual([tab, ["Could not be read: The disk is slow."]]);
      core.on("grant.list", () => ({ grants: [], groups: [], problem: "It is torn" }));
      core.on("ledger.list", () => ({ changes: [], unreadable: "It is torn" }));
      view.refresh();
      await settle();
      expect([tab, said()]).toEqual([tab, ["Could not be read: It is torn"]]);
      await escape();
    }
  });
});

describe("the way back", () => {
  test("what was changed is listed with who did it, read again when something new is, and undone", async () => {
    await open("safety/Undo history");
    expect(named("SettingRow").filter(({ args }) => /^change-/.test(args[0])).map((one) => [one.args[1], last(one, "description").split(" · ")[0]])).toEqual([["Changed 40", "Atlas"], ["Update · review", "Outside Deckhand"]]);
    await press("change-chg_40-undo");
    expect(changes()).toEqual([{ type: "ledger.undo", what: { kind: "change", change: "chg_40" } }]);
    ledger = { changes: [change(41, { by: { kind: "user_here" } })], recovered: "ledger.1" };
    show({ atlas: { last_change: "chg_41" } }); // somebody changed something
    await settle();
    expect([label("change-chg_41"), hint("change-chg_41").split(" · ")[0], texts().includes("An older record was taken: ledger.1")]).toEqual(["Changed 41", "You", true]);
    expect([disabled("undo-last-go"), hint("undo-last")]).toEqual([true, "Nothing that can be undone."]);
    // the last thing that was done here, by its name
    core.on("agent.configure", () => (show({ atlas: { last_change: "chg_41" } }), { change: "chg_41" }));
    view.do(cx, { type: "agent.configure", harness: "pi", set: { kind: "flags" }, place: EVERY });
    await settle();
    expect(hint("undo-last")).toBe("Changed 41");
    await press("undo-last-go");
    expect(changes().at(-1)).toEqual({ type: "ledger.undo", what: { kind: "change", change: "chg_41" } });
    await press("history-open");
    expect([ran, view.shell.is_open()]).toEqual([["atlas_tab_history_safety"], false]);
  });
});

describe("what lifts a refusal", () => {
  const lifted = (setting: SettingRef, ...also: SettingRef[]) => Object.assign(refuse("not_permitted", "Agents may not do that."), {}) && (() => {
    const it = refuse("not_permitted", "Agents may not do that.");
    Object.assign(it.refusal, { lift: { setting, also } });
    return it;
  })();
  const ONE: PolicyChange[] = [
    { kind: "capability", role: "job", capability: "services", decision: "allow" }, { kind: "act", role: "tab_agent", act: "delete", decision: "ask" }, { kind: "control", role: "tab_agent", control: "workspace" },
    { kind: "reach", role: "tab_agent", reach: "all_local" }, { kind: "preset", preset: "balanced" }, { kind: "preset", preset: "free", role: "job" },
  ];
  const WORDS = ["Jobs · Services: Allow", "Agents in tabs · Delete: Ask", "Agents in tabs · Handles: Your workspace", "Agents in tabs · Reach: This Mac", "Balanced", "Jobs · Free"];

  // Rust's `crates/deckhand-protocol/tests/it/authority.rs` proves `authority::decide` lift resolution across >10,000 cases.
  // Here we prove Settings's panel contract: rendering every SettingRef variant by name, refusing to send before Confirm,
  // dispatching the exact protocol command from `lift` on Confirm, and leaving the subsequent retry unblocked.
  test("is offered by its name, sent as it came only after a yes, and leaves retry unblocked", async () => {
    const places = [[EVERY, "every project"], [{ project: "prj_1" }, "One"], [{ project: "prj_77" }, "that project"]] as const;
    const cases: [SettingRef, string, object][] = [
      ...places.flatMap(([place, where]) => ONE.map((change, i): [SettingRef, string, object] => [{ kind: "policy", change, place: place as Place }, `${WORDS[i]}, in ${where}`, set(change, place)])),
      [{ kind: "policy", change: { kind: "script", act: "delete", decision: "allow" }, place: EVERY }, "Scripts · Delete: Allow, in every project", set({ kind: "script", act: "delete", decision: "allow" })],
      ...["plugin.set_enabled", "memory.set_enabled", "web.set_access", "machine.set_enabled"].map((command): [SettingRef, string, object] => [{ kind: "switch", command: command as "web.set_access" }, "turn on “", { type: command, on: true }]),
    ];
    const trigger = { type: "project.rename", project: "prj_1", name: "One" } as const;
    await open("safety");
    for (const [ref, words, command] of cases) {
      let liftedOnce = false;
      core.on("policy.set", () => ((liftedOnce = true), {}));
      if (ref.kind === "switch") core.on(ref.command as "web.set_access", () => ((liftedOnce = true), {}));
      core.on("project.rename", () => (liftedOnce ? {} : lifted(ref)));
      const before = changes().length;
      view.do(cx, trigger);
      await settle();
      expect([words, question()[2].includes(`It takes: ${words}`), question()[2].startsWith("Agents may not do that."), changes().slice(before)]).toEqual([words, true, true, [trigger]]);
      await no(); // no is no: nothing lifted
      expect(changes().slice(before)).toEqual([trigger]);
      view.do(cx, trigger);
      await settle();
      await sure();
      expect([changes().slice(before), toasts]).toEqual([[trigger, trigger, command], [["Changed. Try it again.", "success"]]]);
      view.do(cx, trigger);
      await settle();
      expect([words, view.sure.is_open(), changes().slice(before), toasts]).toEqual([words, false, [trigger, trigger, command, trigger], [["Changed. Try it again.", "success"]]]);
      toasts.length = 0;
    }
  });

  test("names every setting it takes, in their order, and what a preset among them takes away", async () => {
    await begin(chose({ everywhere: OWN }));
    const also: SettingRef = { kind: "policy", change: ONE[0], place: EVERY };
    core.on("grant.pause", () => lifted({ kind: "policy", change: ONE[4], place: EVERY }, also, { kind: "switch", command: "plugin.set_enabled" }));
    await open("safety/Agent access");
    await press("grant-0-pause");
    expect(question()[2]).toBe("Agents may not do that. It takes: Balanced, in every project; Jobs · Services: Allow, in every project; turn on “Mods enabled”. These choices of yours are lost: Atlas (Files: Ask, Delete: Allow); Jobs (Free); Scripts (Quit Deckhand: Deny).");
    await sure();
    expect(changes().slice(1)).toEqual([set(ONE[4]), set(ONE[0]), { type: "plugin.set_enabled", on: true }]);
  });

  test("goes by the core's word alone: no button without it, nor for what only the user can say to what", async () => {
    await open("safety/Agent access");
    for (const no of [refuse("not_permitted", "It takes: Balanced, in every project."), lifted({ kind: "setting", name: "close_confirm" })]) {
      core.on("grant.pause", () => no);
      toasts.length = 0;
      await press("grant-0-pause");
      expect([view.sure.is_open(), toasts]).toEqual([false, [[no.refusal.message, "danger"]]]);
    }
  });

  test("is the user's alone, at this machine: nobody else may send what this page does", () => {
    const { commands } = JSON.parse(readFileSync(`${ROOT}../../schema/smt/authority.json`, "utf8"));
    for (const command of ["policy.set", "standing_approval.add", "standing_approval.revoke", "token.copy_control", "plugin.set_enabled"]) expect([command, commands[command].agents, commands[command].plugins, commands[command].scripts, commands[command].users]).toEqual([command, "never", "never", false, { here: "allow", browser: "refuse", elsewhere: "refuse" }]);
    for (const command of ["grant.create", "grant.resume"]) expect([command, commands[command].agents, commands[command].plugins, commands[command].scripts]).toEqual([command, "never", "never", false]);
  });
});

describe("the page", () => {
  const SCENES = [...["", ...ROLES.map((role) => `${role}-lists`), "scripts"].map((unfolded) => ["Permissions", { unfolded }] as const), ["Permissions", { ruled: "prj_1", unfolded: "atlas-lists" }] as const, ["Approvals", {}] as const, ["Agent access", { unfolded: "grant-0" }] as const, ["Undo history", {}] as const];
  const FULL = chose({ everywhere: OWN, projects: { prj_1: [{ kind: "reach", role: "job", reach: "same_project" }] }, unread: [{ project: "prj_2" }], approvals: APPROVALS });
  const reach = async ([tab, more]: (typeof SCENES)[number]) => (await open(`safety/${tab}`), view.set(cx, { ruled: "", ...more }));
  /** What would change something, and can be pressed. */
  const live = () => [
    ...named("Button").filter((one) => !last(one, "disabled")).map(({ args }) => args[0]).filter((id) => !/^(undo|settings-|history-open|grant-\d-narrow|policy-back)|-(show|hide)$/.test(id)),
    ...named("SegmentedControl").map(({ args }) => args[0]), ...cards().map((one) => last(one, "label")),
  ];

  test("before anything is read it says so: nothing is shown as chosen, off or empty, nor can be changed", async () => {
    await begin(NOTHING);
    core.on("grant.list", () => LATER);
    core.on("ledger.list", () => LATER);
    for (const scene of SCENES.filter(([, more]) => !("ruled" in more))) {
      await reach(scene);
      const said = [...texts(), ...pills(), ...named("SettingRow").flatMap((one) => [one.args[1], last(one, "description")])];
      expect([scene, said.includes("Not read yet"), live().filter((id) => id !== "control-token-copy"), said.filter((text) => /^(None|No agent|No other|Custom)/.test(text ?? "")), lit(), pills().filter((words) => words !== "Not read yet")]).toEqual([scene, true, [], [], [], []]);
    }
    // read, but not told here: says "Not available yet", never "Not read yet"
    await begin({ settings: SEEN.settings });
    await open("safety");
    expect([live().filter((id) => !/token/.test(id)), texts().includes("Not available yet"), hint("atlas-lists"), hint("confirm_policy")]).toEqual([[], true, "Not available yet", "Not available yet"]);
    // unread without policy still reports "could not be read"
    await begin({ settings: { ...SEEN.settings, policy: { ...SEEN.settings!.policy, unread: [EVERY] } } });
    await open("safety");
    expect(last(named("SettingsGroup", "Jobs")[0], "description")).toContain("unless an agent grant covers it");
    expect(named("SettingsGroup", "Could not be read").length).toBe(1);
  });

  test("only the actions offered now can change Safety", async () => {
    await begin(FULL);
    for (const scene of SCENES) {
      await reach(scene);
      const offered = live();
      show({ actions: { can: ["view.focus"] } });
      await settle();
      expect([scene, offered.length > 0, live()]).toEqual([scene, true, []]);
      show({ actions: SEEN.actions });
      await settle();
      expect(live()).toEqual(offered);
    }
    await open("safety/Agent access");
    show({ actions: { can: ["view.focus", "grant.pause"] } });
    await settle();
    expect(live()).toEqual(["grant-0-pause"]);
  });

  test("while the core is not connected, or has not answered, it shows what holds and nothing can be changed", async () => {
    await begin(FULL);
    for (const scene of SCENES) {
      await reach(scene);
      const could = live();
      setUi({ core: { state: "offline" } });
      await settle();
      expect([scene, could.length > 0, live()]).toEqual([scene, true, []]);
      setUi({ core: { state: "connected" } });
      await settle();
      expect(live()).toEqual(could);
    }
    await reach(SCENES[1]);
    const stale = [named("SegmentedControl", "atlas-act-quit-pick")[0], named("SegmentedControl", "atlas-reach-pick")[0]].map((one) => last(one, "on_select"));
    const cardOf = last(cards()[0], "on_click"), button = last(named("Button", "control-token-copy")[0], "on_click");
    core.on("policy.set", () => LATER);
    await choose("atlas-area-files-pick", "Deny");
    expect([live(), texts().includes("Ask"), changes().length]).toEqual([[], true, 1]);
    // a press that was on its way, from before that, is none
    for (const handler of stale) handler(0, cx);
    for (const handler of [cardOf, button]) handler({}, cx);
    await settle();
    expect([changes().length, view.sure.is_open()]).toEqual([1, false]);
    core.finish(core.running("policy.set"), {});
    await settle();
    expect(live().length).toBeGreaterThan(0);
    // open forms and confirmations do not send after going offline
    await open("safety/Approvals");
    await press("approval-add");
    field("text").set_value("merge");
    setUi({ core: { state: "offline" } });
    await settle();
    expect(last(named("FormModal", view.dialog)[0], "submit_disabled")).toBe(true);
    view.submit(cx);
    await settle();
    expect(changes().length).toBe(0);
    setUi({ core: { state: "connected" } });
    await settle();
    view.dialog.dismiss();
    await open("safety/Permissions");
    await card("Free");
    setUi({ core: { state: "offline" } });
    await settle();
    await sure();
    expect(changes().length).toBe(0);
  });

  test("a change that is refused leaves what holds, and a late no leaves what was typed since", async () => {
    core.on("policy.set", () => refuse("busy", "Not now"));
    await open("safety");
    await choose("atlas-reach-pick", "Its session");
    expect([toasts, now("atlas-reach-pick")]).toEqual([[["Not now", "danger"]], "Your machines"]);
    await open("safety/Approvals");
    core.on("standing_approval.add", () => LATER);
    await press("approval-add");
    await fill({ text: "first" });
    field("text").set_value("second");
    core.finish(core.running("standing_approval.add"), refuse("no_room", "Revoke one first"));
    await settle();
    expect([view.dialog.is_open(), field("text").value(), view.problem, toasts]).toEqual([true, "second", "", [["Revoke one first", "danger"]]]);
    // one that is done late doesn't close it either
    await fill({ text: "second" });
    field("text").set_value("third");
    core.finish(core.running("standing_approval.add"), {});
    await settle();
    expect([view.dialog.is_open(), field("text").value()]).toEqual([true, "third"]);
  });

  test("a list that comes late does not replace a newer one", async () => {
    core.on("grant.list", () => LATER);
    await open("safety/Agent access");
    view.refresh();
    await settle();
    const [older, newer] = core.runningAll("grant.list").slice(-2);
    core.finish(newer, { grants: [PAUSED], groups: [] });
    await settle();
    core.finish(older, { grants: [GRANT], groups: [] });
    await settle();
    expect(label("grant-0")).toBe("Codex · default");
  });

  test("all that is found is there to be marked, whatever the core has, and for every project", async () => {
    for (const [name, views] of [["all", FULL], ["none", chose({})], ["nothing yet", NOTHING]] as const) {
      await begin(views);
      await open("safety");
      const all = index().filter(({ id, place }: { id: string; place: string }) => id && place.startsWith("safety."));
      expect(all.map(({ id }: { id: string }) => id).sort()).toEqual(["approval-new", "confirm_close", "confirm_policy", "control_token", "grant-new", "permission_level", "policy-areas", "policy-control", "policy-projects", "policy-reach", "undo-last"]);
      for (const one of all) {
        view.set(cx, { ruled: "prj_1" });
        view.go(cx, one);
        expect([name, one.id, marked().length, view.ruled]).toEqual([name, one.id, 1, ""]);
      }
    }
  });

  test("ids are said once, and a state is drawn in one place, also in each form", async () => {
    await begin(FULL);
    const check = (where: string) => {
      const [said, states] = [ids(), draw().flatMap((one) => [one.args, ...one.calls.map((call) => call.args)].flat()).filter((given) => STATES.includes(given?.kind))];
      expect([where, said.filter((id, i) => said.indexOf(id) !== i), states.filter((one, i) => states.indexOf(one) !== i).length]).toEqual([where, [], 0]);
    };
    for (const scene of SCENES) {
      await reach(scene);
      check(scene[0]);
      for (const id of ids().filter((id) => /^(approval|grant)-add$/.test(id))) (await press(id), check(id));
    }
  });

  test("whatever is pressed is a command that the core takes", async () => {
    const types = new Set<string>();
    const given: Record<string, (one: Drawn) => unknown[]> = { on_click: () => [{}, cx], on_change: () => [true, cx], on_select: (one) => [(last(one, "index") + 1) % one.args[1].length, cx] };
    const handlers = () => {
      const drawn = draw(), rail = new Set(drawn.find(({ component }) => component === "ListDetailShell")!.calls.filter(({ name }) => name === "row").flatMap(({ args }) => all(args[0])));
      return drawn.filter((one) => !rail.has(one) && !last(one, "disabled")).flatMap((one) => one.calls.filter(({ name }) => given[name]).map(({ name, args }) => ({ key: `${one.component} ${typeof one.args[0] === "string" ? one.args[0] : last(one, "label")} ${name}`, does: () => args[0](...given[name](one)) })));
    };
    const pressed = new Set<string>(); // (what is on each scene is pressed once)
    await begin(FULL);
    for (const scene of SCENES) {
      await reach(scene);
      for (const [i, { key }] of handlers().entries()) {
        if (pressed.has(key)) continue;
        pressed.add(key);
        await reach(scene);
        expect(typeof handlers()[i].does()?.then).toBe("undefined"); // the runtime takes no promise from a callback
        await settle(); // (fails for a command that the protocol doesn't have)
        if (view.sure.is_open()) await sure();
        if (view.form) await fill(Object.fromEntries(view.form.fields.filter(({ state }: any) => !state.value()).map(({ key, kind }: any) => [key, kind === "many" ? "skill" : key === "targets" ? "skill:x" : key === "role" ? "" : "x"])));
        for (const { type } of changes()) types.add(type);
      }
      await escape();
    }
    expect([...types].sort()).toEqual(["grant.create", "grant.narrow", "grant.pause", "grant.resume", "grant.revoke", "grant.undo_group", "ledger.undo", "policy.set", "setting.set", "standing_approval.add", "standing_approval.revoke", "token.copy_control"]);
  });
});
