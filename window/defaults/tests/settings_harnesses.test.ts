// Settings: the harnesses, a project, Atlas and its jobs. (What draws them: settings_core.ts.)
import { beforeEach, describe, expect, test } from "bun:test";
import type { AgentRuleListReply, ToolsReply } from "../../../schema/v2/protocol.gen.js";
import { all, type Drawn, last, STATES } from "./load";
import { changes as asked, copied, core, cx, draw, escape, field, fill, focus, focuses, LATER, model, named, open, own, press, ran, refuse, SEEN, sent, settle, setUi, show, start, store, sure, SWITCHES, toasts, view } from "./settings_core";
const { index, placeFor, readLimit, TABS } = model;

const CORE_ID: Record<string, string> = { pi: "pi", claude: "claude", codex: "codex", agy: "antigravity", copilot: "copilot" };
const AGENTS = Object.keys(CORE_ID);
const ready = (harness: string, more: object = {}) => ({ harness, name: harness, state: "ready", ...more });
const about = (harness: string, more: object = {}) => ({ harness, name: harness, installed: true, can: {}, isolation: "yes", terminals: true, version: "1.2.3", ...more });
const accounts = (harness: string) => [
  { harness, account: harness, is_default: true, can_remove: false, signed_in: true, folder: `/home/me/.${harness}` },
  { harness, account: "Work", is_default: false, can_remove: true, signed_in: true, method: "Google account", models: 3, folder: `/home/me/.${harness}-work` },
];
const RULE = { rule: "rule_1", harness: "pi", row: "pi-subagents", pending: true, status: [{ pattern: "Busy", means: "working" }], by: { kind: "plugin", plugin: "tidy" }, min_version: "1.0.0", install: "pi install {row}", runs_install: "pi install pi-subagents" };
const START = { everywhere: [ready("pi"), ready("claude", { account: "claude" }), ready("codex", { account: "codex" }), ready("antigravity", { account: "antigravity" }), { ...ready("copilot"), state: "missing", install: { item: "cli", target: "copy", command: "brew install --cask copilot-cli", update: false, runs_here: true } }], projects: [], last: "claude" };
const SETTINGS = { ...SEEN.settings, accounts: ["claude", "codex", "antigravity"].flatMap(accounts), choices: [], job_pi: "/opt/pi" };
const TOOLS = { place: { project: "prj_1" }, harnesses: Object.values(CORE_ID).map((id) => about(id, id === "pi" ? { models: ["a/model", "c/model"] } : {})), tools: [], managed_only: { everywhere: false, here: "inherit", on: false }, instruction_files: [], templates: [], links: [] };
const NOTHING = Object.fromEntries(Object.keys(SEEN).map((name) => [name, undefined]));
let rules: object[] = [];

async function begin(views: object = {}, more: object[] = [RULE]) {
  rules = more;
  await start({ start: START, settings: SETTINGS, tools: TOOLS, usage: { rows: [{ harness: "claude", state: { kind: "read" }, refreshing: false, limit_reached: false, plan: "Max" }], roles: [] }, ...views });
  core.on("agent.rule.list", () => ({ rules }) as AgentRuleListReply);
  core.on("agent.rule.set", () => ({ rule: "rule_2", pending: false }));
  core.on("agent.start", () => ({ agent: "agt_1" }));
  core.on("agent.account.add", () => ({ account: "X" }));
  core.on("agent.restart", () => ({ now: [], once_idle: [], cant: [] }));
  core.on("agent.configure_reset", () => ({ change: "chg_2" }));
  core.on("file.open", () => ({ tab: "tab_1", session: "ses_1" }));
  core.on("library.tools", () => ({ tools: ["on", "inherit"].map((here, i) => ({ tool: `t${i}`, name: "t", kind: "skills", on: true, managed: true, locked: false, state: "loaded", everywhere: "on", here, applies: "live" })), managed_only: TOOLS.managed_only }) as ToolsReply);
}
beforeEach(() => begin());

/** What was sent, but for what the pages read. */
const changes = () => asked().filter(({ type }) => !["library.tools", "agent.rule.list"].includes(type));
/** The settings, with these choices of the harnesses. */
const choosing = (...choices: object[]) => show({ settings: { choices } });
const configure = (harness: string, set: object, place: object = { default: true }) => ({ type: "agent.configure", harness, set, place });
const flip = async (id: string, on: boolean) => (last(named("Switch", id)[0], "on_change")(on, cx), await settle());
const save = async (key: string, value: string) => {
  view.edits[key].set_value(value); // the row shows it from then on, whatever comes of it
  last(named("InlineEditRow", view.edits[key])[0], "on_save")(value, cx);
  await settle();
};
const select = async (key: string, value: string) => (view.selects[key].set_value(value), last(named("Select", view.selects[key])[0], "on_change")(value, cx), await settle());
const ids = () => draw().filter((one) => ["Button", "IconButton", "Switch", "SegmentedControl", "Tabs", "SettingRow"].includes(one.component)).map((one) => one.args[0]);
const texts = () => named("Text").map(({ args }) => args[0]);
const pills = () => named("StatusPill").map(({ args }) => args[1]);
const hint = (id: string) => last(named("SettingRow", id)[0], "description");
const disabled = (id: string) => last([...named("Button", id), ...named("Switch", id)][0], "disabled");
const options = (key: string) => field(key).options.map(({ value }: { value: string }) => value);
const values = (...keys: string[]) => keys.map((key) => field(key).value());
const marked = () => named("Row").filter((one) => last(one, "label") === "The setting you looked for");
/** Opens a page, does one thing, and expects just these commands. */
const does = async (page: string, act: () => Promise<unknown>, ...commands: object[]) => (await open(page), await act(), expect(changes()).toEqual(commands));

describe("what is changed", () => {
  test("accounts, with the commands of their own agent", async () => {
    for (const id of ["claude", "codex", "agy"]) {
      const harness = CORE_ID[id];
      const more = async (what: string) => (view.set(cx, { unfolded: `${id}-account-1` }), await press(`${id}-account-1-${what}`));
      await does(`harnesses/${id}`, () => more("use"), { type: "agent.account.set_default", harness, account: "Work" });
      await open(`harnesses/${id}`);
      await more("remove");
      expect([view.sure.is_open(), changes()]).toEqual([true, []]); // asked first
      await sure();
      expect(changes()[0]).toEqual({ type: "agent.account.remove", harness, account: "Work" });
      view.set(cx, { unfolded: `${id}-account-0` });
      expect(ids()).not.toContain(`${id}-account-0-remove`); // the shell's own stays
      await open(`harnesses/${id}`);
      await press(`${id}-account-add`);
      field("dir").set_value("~/.x");
      expect(named("Text", "Give the whole path, from /.")).toHaveLength(1);
      await fill({ dir: "/me/.x", label: "X" });
      expect(changes()[0]).toEqual({ type: "agent.account.add", harness, folder: "/me/.x", label: "X", ...(id === "agy" && { sign_in: { method: "oauth-personal" } }) });
    }
    // Antigravity makes a new profile by its name alone, and Google Workspace says for which project
    await open("harnesses/agy");
    await press("agy-account-add");
    expect(view.missing()).toBe("Give a folder, or the name of a new profile.");
    field("label").set_value("new");
    field("method").set_value("oauth-business");
    expect(view.missing()).toBe("Enter the Google Cloud project and location.");
    field("gcp_project").set_value("p");
    expect(view.missing()).toBe("Enter the Google Cloud location.");
    await fill({ gcp_location: "eu" });
    expect(changes()[0]).toEqual({ type: "agent.account.add", harness: "antigravity", label: "new", sign_in: { method: "oauth-business", cloud_project: "p", cloud_location: "eu" } });
  });

  test("an account a project chose is given back before it can go", async () => {
    choosing({ harness: "claude", project: "prj_1", account: "Work" }, { harness: "claude", project: "prj_2", account: "Work" });
    await open("harnesses/claude");
    view.set(cx, { unfolded: "claude-account-1" });
    expect([hint("claude-account-1"), disabled("claude-account-1-remove")]).toEqual(["Google account · 3 models · 2 projects have it chosen", true]);
    await press("claude-account-1-free-prj_1");
    await press("claude-account-1-free-all");
    const free = (project: string) => configure("claude", { kind: "account" }, { project });
    expect(changes()).toEqual([free("prj_1"), free("prj_1"), free("prj_2")]);
    choosing({ harness: "claude", project: "prj_1", last_account: "Work" });
    await settle();
    expect([disabled("claude-account-1-remove"), texts().includes("Used last in One.")]).toEqual([false, true]);
    // whose it is isn't known when their choices can't be read
    show({ settings: { choices: [], choices_problem: "It is torn" } });
    await settle();
    expect(disabled("claude-account-1-remove")).toBe(true);
  });

  test("an account is signed in to, started, shown and renamed back", async () => {
    const begun = { type: "agent.start", harness: "codex", place: { kind: "session", project: "prj_1" }, account: "Work" };
    for (const [act, command, leaves] of [["sign-in", begun, true], ["start", begun, true], ["reveal", { type: "file.reveal_outside", path: "/home/me/.codex-work" }, false]] as const) {
      await does("harnesses/codex", () => (view.set(cx, { unfolded: "codex-account-1" }), press(`codex-account-1-${act}`)), command);
      expect([act, view.shell.is_open(), toasts]).toEqual([act, !leaves, act === "sign-in" ? [["Sign in on Codex's own screen, in its first tab."]] : []]);
    }
    await does("harnesses/codex", async () => (view.set(cx, { unfolded: "codex-account-1" }), await press("codex-account-1-rename"), await fill({ label: "" })), { type: "agent.account.rename", harness: "codex", account: "Work", label: "" });
    view.set(cx, { harness: "agy", unfolded: "agy-account-1" });
    expect(ids()).not.toContain("agy-account-1-sign-in"); // it signs in from pi
    await press("agy-account-1-login");
    expect([copied, toasts]).toEqual([["/antigravity login Work"], [["Copied: paste it in a pi tab to sign in"]]]);
    // with no session on screen it asks which project, and without a project there is none to work in
    show({ desk: { session: undefined, project: undefined } });
    await does("harnesses/agy", async () => (view.set(cx, { unfolded: "agy-account-1" }), await press("agy-account-1-start"), await fill({ project: "prj_2" })), { ...begun, harness: "antigravity", place: { kind: "session", project: "prj_2" } });
    show({ projects: { prj_1: undefined, prj_2: undefined } });
    await does("harnesses/agy", () => (view.set(cx, { unfolded: "agy-account-1" }), press("agy-account-1-start")));
    expect(toasts).toEqual([["Add a project first: a session works in one", "warning"]]);
  });

  test("one whose folder is gone can only be looked at, renamed and removed", async () => {
    show({ settings: { accounts: accounts("claude").map((one, i) => (i ? { ...one, signed_in: undefined, problem: "Its folder is gone" } : { ...one, signed_in: false })) } });
    await open("harnesses/claude");
    view.set(cx, { unfolded: "claude-account-1" });
    expect(["use", "sign-in", "start", "rename", "remove"].map((what) => disabled(`claude-account-1-${what}`))).toEqual([true, true, true, false, false]);
    expect([hint("claude-account-1"), pills().includes("Unavailable"), pills().includes("Signed out"), ids().includes("claude-account-1-reveal")]).toEqual(["Google account · 3 models · Its folder is gone", true, true, false]);
  });

  test("the default model starts from what is saved, and the thinking stays when only that is changed", async () => {
    choosing({ harness: "pi", model: "b/model", thinking: "high", fallback: "c/model" });
    await open("harnesses/pi");
    expect(hint("pi-model")).toBe("b/model · Thinking: High · Then c/model");
    await press("pi-model-set");
    expect([values("model", "thinking", "fallback"), options("model")]).toEqual([["b/model", "high", "c/model"], ["", "a/model", "c/model", "b/model"]]); // pi's own list, and the one that is set
    await fill({ model: "a/model" });
    await does("harnesses/pi", async () => (await press("pi-model-set"), await fill({ thinking: "low" })), configure("pi", { kind: "model", model: "b/model", thinking: "low" }));
    await does("harnesses/pi", async () => (await press("pi-model-set"), await fill({ fallback: "" })), configure("pi", { kind: "fallback" }));
    await does("harnesses/pi", async () => (await press("pi-model-set"), await fill({}))); // nothing was changed
    // what somebody else changed while the form was open is not put back
    await open("harnesses/pi");
    await press("pi-model-set");
    choosing({ harness: "pi", model: "b/model", thinking: "minimal" });
    await settle();
    await fill({ model: "a/model" });
    expect(changes()).toEqual([configure("pi", { kind: "model", model: "a/model", thinking: "minimal" })]);
    // an agent that doesn't say which models it has takes the name it is given
    await does("harnesses/codex", async () => (await press("codex-model-set"), await fill({ model: "gpt", fallback: "mini" })), configure("codex", { kind: "model", model: "gpt" }), configure("codex", { kind: "fallback", model: "mini" }));
  });

  test("the launch options start from what is saved, and are warned about where they make an agent ask less", async () => {
    choosing({ harness: "claude", flag_count: 2, flags: "--verbose --x" }, { harness: "codex", flag_count: 1 });
    await open("harnesses/claude");
    expect(hint("claude-flags")).toBe("2 options saved");
    await press("claude-flags-set");
    expect(values("flags")).toEqual(["--verbose --x"]);
    const warned = (flags: string) => (field("flags").set_value(flags), texts().some((text) => text.includes("without asking you first")));
    for (const [flags, warns] of [["--verbose", false], ["--dangerously-skip-permissions", true], ["--dangerously-skip-permissions=false", false], ["--permission-mode=plan", true], ["--add-dir /settings", false], ["--settings x.json", true]] as const) expect([flags, warned(flags)]).toEqual([flags, warns]);
    await fill({ flags: "" });
    expect(changes()).toEqual([configure("claude", { kind: "flags" })]);
    // here they are only counted: that isn't none
    await open("harnesses/codex");
    await press("codex-flags-set");
    expect([values("flags"), view.form.description.includes("not shown here")]).toEqual([[""], true]);
    for (const flags of ["--yolo", "-s danger-full-access", "-a never", "--full-auto", "-c sandbox_mode=x"]) expect([flags, warned(flags)]).toEqual([flags, true]);
    for (const [id, flags] of [["agy", "--mode auto"], ["copilot", "--allow-all-tools"]]) (await open(`harnesses/${id}`), await press(`${id}-flags-set`), expect([id, warned(flags), warned("--model x")]).toEqual([id, true, false]));
  });

  test("an agent that is to ask nobody is asked about first, and never when it is to ask again", async () => {
    for (const [id, name] of [["claude", "claude_skip_permissions"], ["codex", "codex_full_access"]]) {
      const set = (on: boolean) => configure(id, { kind: "skip_permissions", on });
      await open(`harnesses/${id}`);
      await flip(`${name}-switch`, true);
      expect([view.sure.is_open(), changes()]).toEqual([true, []]);
      await sure();
      expect(changes()).toEqual([set(true)]);
      await does(`harnesses/${id}`, () => flip(`${name}-switch`, false), set(false));
    }
    await does("harnesses/claude", () => flip("claude_usage_statusline-switch", false), { type: "usage.set_sources", harness: "claude", status_line: false });
    await does("harnesses/claude", () => flip("claude_usage_background-switch", true), { type: "usage.set_sources", harness: "claude", background: true });
  });

  test("a project's choices say what decided each, and are changed and given back one by one", async () => {
    const own = { harness: "claude", project: "prj_1", account: "Work", thinking: "high", flag_count: 1, flags: "--verbose" };
    choosing({ harness: "claude", model: "opus", skips_permissions: true }, own, { harness: "claude", project: "prj_2", last_account: "Work" });
    await open("project");
    /** What the page says of Claude Code here: each choice, and why. */
    const said = () => {
      const [from, to] = ["claude", "codex"].map((id) => draw().findIndex((one) => one.component === "SettingRow" && one.args[0] === `project-harness-${id}`));
      return draw().slice(from, to).filter(({ component }) => ["Text", "StatusPill"].includes(component)).map(({ component, args }) => args[component === "Text" ? 0 : 1]);
    };
    expect(said()).toEqual(["Account", "Work", "This project", "Model", "opus", "Global default", "Thinking", "High", "This project", "Fallback model", "None", "Harness", "Launch options", "--verbose", "This project", "Permissions", "Never asks", "Global default"]);
    view.pickProject("prj_2", cx);
    expect(said().slice(0, 3)).toEqual(["Account", "Work", "Last used"]);
    view.pickProject("prj_1", cx);
    const place = { project: "prj_1" };
    await does("project", () => press("project-harness-claude-account-default"), configure("claude", { kind: "account" }, place));
    await does("project", () => press("project-harness-claude-thinking-default"), configure("claude", { kind: "model" }, place)); // (its model is not its own)
    await does("project", () => press("project-harness-claude-reset"), configure("claude", { kind: "account" }, place), configure("claude", { kind: "model" }, place), configure("claude", { kind: "flags" }, place));
    await open("project");
    await press("project-harness-claude-set");
    expect([values("account", "model", "thinking", "flags", "skip_permissions"), options("thinking")]).toEqual([["Work", "", "high", "--verbose", ""], ["", "low", "medium", "high", "max"]]);
    expect(field("model").value()).toBe("");
    field("skip_permissions").set_value("yes");
    expect(texts().some((text) => text.includes("without asking you first"))).toBe(true);
    await fill({ skip_permissions: "no", thinking: "max", model: "haiku" });
    expect(changes()).toEqual([configure("claude", { kind: "model", model: "haiku", thinking: "max" }, place), configure("claude", { kind: "skip_permissions", on: false }, place)]);
    await does("project", async () => (await press("project-harness-codex-set"), await fill({ account: "Work" })), configure("codex", { kind: "account", account: "Work" }, place));
    // pi's own project choices are edited and reset cleanly, and an intermediate save updates the comparison baseline
    await does("project", async () => (await press("project-harness-pi-set"), await fill({ model: "a/model" })), configure("pi", { kind: "model", model: "a/model" }, place));
    choosing({ harness: "pi", project: "prj_1", model: "a/model" });
    await open("project");
    await press("project-harness-pi-set");
    core.on("agent.configure", () => LATER);
    await fill({ model: "c/model" });
    field("model").set_value("a/model"); // user edits back to original value while first save is in flight
    choosing({ harness: "pi", project: "prj_1", model: "c/model" });
    core.finish(core.running("agent.configure"), { change: "chg_2" });
    await settle();
    core.on("agent.configure", () => ({ change: "chg_3" }));
    await fill({ model: "a/model" });
    expect(changes().at(-1)).toEqual(configure("pi", { kind: "model", model: "a/model" }, place));
    // an account whose folder is gone cannot be chosen
    show({ settings: { accounts: [...accounts("claude"), { harness: "claude", account: "Lost", is_default: false, can_remove: true, problem: "Its folder is gone" }] } });
    await open("project");
    await press("project-harness-claude-set");
    field("account").set_value("Lost");
    expect(view.missing()).toContain("folder is gone");
  });

  test("an unavailable saved account warns without hiding a permissions warning", async () => {
    choosing({ harness: "claude", project: "prj_1", account: "Lost", skips_permissions: true });
    await open("project");
    await press("project-harness-claude-set");
    expect(texts().some((text) => text.includes("saved account is unavailable"))).toBe(true);
    expect(texts().some((text) => text.includes("without asking you first"))).toBe(true);
    field("account").set_value("");
    expect(texts().some((text) => text.includes("saved account is unavailable"))).toBe(false);
  });

  test("an agent lists the projects that differ, each with the way to its settings", async () => {
    choosing({ harness: "claude", project: "prj_1", account: "Work", flag_count: 2 }, { harness: "claude", project: "prj_2", last_account: "Work" }, { harness: "claude", project: "prj_99", model: "m" });
    await open("harnesses/claude");
    const listed = () => named("SettingRow").filter(({ args }) => /^claude-project-/.test(args[0])).map((one) => [one.args[1], last(one, "description")]);
    expect(listed()).toEqual([["One", "Account: Work · Launch options: 2 options"], ["A project that is gone", "Model: m"]]); // Two follows the defaults
    // one that is not on this Mac any more has no settings to go to: its choices can still be dropped
    expect(ids()).not.toContain("claude-project-prj_99-open");
    await press("claude-project-prj_99-reset");
    expect(changes()).toEqual([configure("claude", { kind: "model" }, { project: "prj_99" })]);
    await press("claude-project-prj_1-open");
    expect([view.page, view.planTarget.id]).toEqual(["project", "prj_1"]);
    // choices that can't be read are not none, and can be started over
    show({ settings: { choices: [], choices_problem: "It is torn" } });
    await does("harnesses/claude", () => press("project-harnesses-reset"), { type: "agent.configure_reset" });
    expect(named("SettingRow", "claude-projects")[0].args[1]).toBe("Could not be read");
    await open("project");
    expect([hint("project-harness-claude"), disabled("project-harness-claude-set")]).toEqual(["Could not be read", true]);
    // if settings arrive before projects, overrides wait as unread rather than offering Reset for a "gone" project
    await begin({ projects: undefined });
    choosing({ harness: "claude", project: "prj_1", model: "m" });
    await open("harnesses/claude");
    expect([named("SettingRow", "claude-projects")[0].args[1], ids().filter((id) => /^claude-project-/.test(id))]).toEqual(["Not read yet", []]);
  });

  test("each agent is offered only what the core does for it", async () => {
    const offers = () => ids().filter((id) => /-(restart|install)-go$/.test(id));
    const seen = async () => {
      const found: string[] = [];
      for (const id of AGENTS) (await open(`harnesses/${id}`), found.push(...offers()));
      return found;
    };
    expect(await seen()).toEqual(["copilot-install-go"]);
    const newer = (harness: string, offer = "version") => ({ harness, offer, later: false });
    show({ status: { offers: [newer("pi"), newer("claude"), newer("codex", "files")] }, start: { everywhere: [{ ...ready("antigravity"), state: "too_old", install: { item: "cli", target: "shown", command: "agy update", update: true, runs_here: true } }, ready("pi", { install: { item: "cli", target: "copy", command: "npm i -g pi", update: true, runs_here: false } })] } });
    expect(await seen()).toEqual(["pi-restart-go", "claude-restart-go", "agy-install-go"]);
    await does("harnesses/claude", () => press("claude-restart-go"), { type: "agent.restart", which: { kind: "changed", harness: "claude", offer: "version" } });
    await does("harnesses/agy", () => press("agy-install-go"), { type: "agent.install", harness: "antigravity", action: "update", item: "cli", target: "shown", command: "agy update" }); // the one that was shown
    expect(view.shell.is_open()).toBe(false); // it runs in a tab
    await open("harnesses/pi");
    await press("pi-step-version-copy");
    expect(copied).toEqual(["npm i -g pi"]);
    await does("harnesses/pi", () => press("pi-again"), { type: "project.rescan" });
    await open("harnesses/rules");
    await press("overlay-add");
    expect(options("harness")).toEqual(["claude", "pi", "codex"]);
  });

  test("setup rules are over an agent's settings only while one waits", async () => {
    await open("harnesses/pi");
    const at = () => [ids().indexOf("harness-rules"), ids().indexOf("pi-model")];
    const [waiting, model] = at();
    expect([waiting >= 0, waiting < model, named("Badge").map(({ args }) => args[0])]).toEqual([true, true, ["1"]]);
    await begin({}, []);
    await open("harnesses/pi");
    expect([at()[0] > at()[1], named("Badge")]).toEqual([true, []]);
    await press("harness-rules");
    expect([view.harness, ids().includes("overlay-add")]).toEqual(["rules", true]);
    // the list of pages says that one waits, whichever is opened first — and refreshes when reopened after closing
    await begin({}, []);
    await open("appearance");
    expect(named("Badge").map(({ args }) => args[0])).not.toContain("1");
    await escape();
    core.on("agent.rule.list", () => ({ rules: [RULE] }));
    await open("appearance");
    expect(named("Badge").map(({ args }) => args[0])).toContain("1");
  });

  test("a setup rule is used as a template, and makes a new one", async () => {
    await open("harnesses/rules");
    expect(hint("overlay-0")).toBe("At least 1.0.0 · Install: pi install pi-subagents · “Busy” means working · From tidy"); // as it would run
    const words = named("Button").map((one) => last(one, "label"));
    expect([words.includes("Use as template…"), words.includes("Edit…")]).toEqual([true, false]);
    await press("overlay-0-template");
    expect(last(named("FormModal", view.dialog)[0], "submit_label")).toBe("Save as new overlay");
    await fill({ min_version: "1.1.0" });
    expect(changes()[0]).toEqual({ type: "agent.rule.set", harness: "pi", row: "pi-subagents", min_version: "1.1.0", install: "pi install {row}", status: RULE.status });
    for (const what of ["approve", "reject", "remove"]) await does("harnesses/rules", () => press(`overlay-0-${what}`), { type: `agent.rule.${what}`, rule: "rule_1" });
    await open("harnesses/rules");
    await press("overlay-add");
    await fill({ harness: "claude", row_id: "claude" });
    expect([changes(), view.missing()]).toEqual([[], "Give a version or a command."]);
  });

  test("Project Settings is of the project on screen, wherever it is opened from", async () => {
    show({ desk: { project: "prj_2" } });
    focus("settings:project_files");
    await settle();
    expect([view.page, sent.filter(({ type }) => type === "library.tools"), hint("project-tools")]).toEqual(["project", [{ type: "library.tools", place: { project: "prj_1" } }], "Skills, subagents, prompts and extensions available in this project."]);
    expect([named("Text", "Project · One only").length, named("SettingRow", "project-tools")[0].args[1], marked()]).toEqual([1, "2 on · 1 set here", []]); // nobody looked for its files
    await does("project", () => press("project-claude-settings-open"), { type: "file.open", path: "/code/one/.claude/settings.json" });
    expect(view.shell.is_open()).toBe(false);
    const begun = (harness: string) => ({ type: "agent.start", harness, place: { kind: "session", project: "prj_1" } });
    await does("project", () => press("project-start-agy-go"), begun("antigravity"));
    expect(view.shell.is_open()).toBe(false);
    await does("project", () => press("project-start-pi-go"), begun("pi"));
    // the last one is first, and one that isn't ready is not there
    await open("project");
    expect(ids().filter((id) => id.startsWith("project-start-"))).toEqual(["claude", "pi", "codex", "agy"].map((id) => `project-start-${id}-go`));
    // and it goes with the session
    show({ sessions: { ses_1: { ...SEEN.sessions!.ses_1, project: "prj_2" } } });
    await settle();
    expect(sent.at(-1)).toEqual({ type: "library.tools", place: { project: "prj_2" } });
    show({ desk: { session: undefined, project: undefined } });
    await settle();
    expect([named("EmptyState").length, ids().filter((id) => id.startsWith("project-"))]).toEqual([1, ["project-new-session"]]);
    await press("project-new-session");
    expect([ran, view.shell.is_open()]).toEqual([["new_session"], false]);
  });

  test("Project Settings has the projects on its left, and shows the one that is chosen", async () => {
    const list = () => named("ListDetailShell")[0].calls.filter(({ name }) => name === "row").flatMap(({ args }) => all(args[0])).filter((one) => one.component === "Row" && last(one, "on_click"));
    const choose = async (label: string) => (last(list().find((one) => last(one, "label") === label), "on_click")({}, cx), await settle());
    const chosen = () => list().filter((one) => last(one, "selected")).map((one) => last(one, "label"));
    await open("project");
    expect([last(list()[0], "label"), chosen()]).toEqual(["All settings", ["One"]]);
    await choose("Two");
    expect([chosen(), named("Text", "Project · Two only").length, asked()]).toEqual([["Two"], 1, [{ type: "library.tools", place: { project: "prj_2" } }]]);
    await press("project-start-pi-go");
    expect(changes().at(-1)).toEqual({ type: "agent.start", harness: "pi", place: { kind: "session", project: "prj_2" } });
    await open("project");
    await choose("Two");
    await flip("memory-prj_1-linked", true); // of the one that is chosen, not of the one on screen
    expect(changes()).toEqual([{ type: "memory.link_projects", project: "prj_2", other: "prj_1", linked: true }]);
    await choose("All settings");
    expect([view.page, view.planTarget.id]).toEqual(["appearance", "prj_1"]);
  });

  test("memory is linked with the project on screen, by its name", async () => {
    show({ desk: { project: "prj_2" }, settings: { memory_links: [{ project: "prj_2", other: "prj_1" }] } }); // (one row for the two, in either order)
    await open("atlas/Memory");
    expect([named("SettingsGroup", "Memory linked with One").length, last(named("Switch", "memory-prj_2-linked")[0], "checked")]).toEqual([1, true]);
    await flip("memory-prj_2-linked", false);
    expect(changes()).toEqual([{ type: "memory.link_projects", project: "prj_1", other: "prj_2", linked: false }]);
    show({ desk: { session: undefined, project: undefined } });
    await settle();
    expect(ids().filter((id) => /^memory-prj/.test(id))).toEqual([]);
  });

  test("Atlas's prompt is opened where the core has it", async () => {
    await does("atlas", () => press("atlas-prompt-edit")); // the window's action finds it, in a folder of its own too
    expect([ran, view.shell.is_open()]).toEqual([["agent_prompt"], false]);
  });

  test("Atlas's name and model, what is remembered, and what a job may cost", async () => {
    show({ atlas: { model: "a/model", thinking: "high" } });
    await does("atlas", () => save("agent_name", " Ada "), { type: "atlas.set_name", name: "Ada" });
    await does("atlas", () => select("model", "c/model"), { type: "atlas.set_model", model: "c/model", thinking: "high" });
    await does("atlas", () => select("model", ""), { type: "atlas.set_model", thinking: "high" });
    await does("atlas/Memory", () => select("retention", "0"), { type: "memory.set_retention", days: 0 });
    await does("atlas/Memory", () => flip("atlas_learns-switch", false), { type: "memory.set_enabled", on: false });
    await does("atlas/Jobs", () => flip("jobs_paused-switch", true), { type: "job.pause", which: { all: true } });
    for (const [id, field] of [
      ["max_cost", "run_usd"], ["timeout", "run_seconds"], ["max_turns", "run_turns"], ["day", "day_usd"], ["week", "week_usd"],
      ["month", "month_usd"], ["concurrency", "at_once"], ["loop_calls", "same_call"], ["stall", "silent_seconds"], ["fail_pause", "failures"],
    ] as const) await does("atlas/Jobs", () => save(id, "7"), { type: "job.set_limits", [field]: 7 });
    await does("atlas/Jobs", () => save("pi_path", " /usr/bin/pi "), { type: "job.set_pi_path", path: "/usr/bin/pi" });
    await does("atlas/Jobs", () => save("pi_path", ""), { type: "job.set_pi_path" });
    // what can't be is said, and the row goes back
    await does("atlas/Jobs", async () => (await save("max_cost", "abc"), await save("pi_path", "pi")));
    expect([toasts.map(([words]) => words), view.edits.max_cost.value(), view.edits.pi_path.value()]).toEqual([["Cost per run: Enter an amount of 0 or more.", "pi for jobs: the whole path is needed, from its first /."], "5", "/opt/pi"]);
    core.on("job.set_limits", () => refuse("busy", "Not now"));
    await open("atlas/Jobs");
    await save("day", "9");
    expect([toasts, view.edits.day.value()]).toEqual([[["Not now", "danger"]], "20"]);
    await does("atlas/Jobs", () => press("jobs-open"));
    expect([ran, view.shell.is_open()]).toEqual([["show_jobs"], false]);
  });
});

describe("what is worked out", () => {
  test("a harness's state and its steps", async () => {
    const steps = () => named("SettingRow").filter(({ args }) => args[0].startsWith("claude-step-")).map((one) => [one.args[1], last(one, "description")]);
    const install = { item: "cli", target: "copy", command: "curl x | bash", update: false, runs_here: false };
    for (const [row, state, left] of [
      [{}, "Installed", []],
      [{ state: "looking" }, "Checking…", []],
      [{ state: "missing", install }, "Not installed", [["Install it", "curl x | bash"], ["Sign in with /login in a Claude Code tab.", undefined]]],
      [{ state: "too_old", needs: "2.0 or newer", install: { ...install, update: true } }, "Update needed", [["Update it: this version is too old for Deckhand · 2.0 or newer", "curl x | bash"]]],
      [{ install: { ...install, update: true } }, "Installed", [["A newer version is there", "curl x | bash"]]],
    ] as const) {
      show({ start: { everywhere: [ready("claude", row)] } });
      await open("harnesses/claude");
      expect([pills()[1], steps()]).toEqual([state, left]);
    }
    show({ start: START, settings: { accounts: [{ ...accounts("claude")[0], signed_in: false }] } });
    await open("harnesses/claude");
    expect([pills()[1], steps()]).toEqual(["Signed out", [["Sign in with /login in a Claude Code tab.", undefined]]]);
    expect(texts()).toContain("Version 1.2.3 · Max · Account: claude");
  });

  test("a limit is a number the core takes", () => {
    expect(readLimit("max_cost", "0.5")).toEqual([0.5, ""]);
    expect(readLimit("stall", " 1 ")).toEqual([1, ""]);
    for (const [id, text] of [["stall", "0"], ["max_turns", "1.5"], ["day", "-1"], ["day", ""], ["day", "x"], ["day", "Infinity"], ["max_turns", "1e10"]]) expect([id, text, readLimit(id, text)[0]]).toEqual([id, text, null]);
  });
});

describe("the pages of these", () => {
  const MOVED = ["harnesses", "project", "atlas"];
  const SCENES = [...[...AGENTS, "rules"].map((id) => `harnesses/${id}`), "project", ...TABS.atlas.map((tab: string) => `atlas/${tab}`)];
  /** What on the page can be pressed and would change something. */
  const live = () => draw().filter((one) => ["Button", "IconButton", "Switch", "Select", "InlineEditRow"].includes(one.component) && !last(one, "disabled")).map((one) => one.args[0]).filter((id) => typeof id !== "string" || !["undo", "settings-close", "settings-return", "harness-rules", "project-tools-open", "atlas-prompt-edit", "jobs-open"].includes(id) && !/-(more|projects-open|open|copy|login)$/.test(id));

  test("before anything is read they say so: nothing is shown as chosen, off or empty, nor can be changed", async () => {
    await begin({ ...NOTHING, start: undefined, tools: undefined, usage: undefined });
    core.on("agent.rule.list", () => LATER);
    for (const scene of SCENES) {
      await open(scene);
      const unread = [...texts(), ...pills(), ...named("SettingRow").flatMap((one) => [one.args[1], last(one, "description")]), ...named("EmptyState").map(({ args }) => args[0])].filter((text) => /^Not read yet/.test(text));
      expect([scene, unread.length > 0, named("Select"), live().filter((id) => !["overlay-add", "project-new-session"].includes(id) && !/-again$/.test(id))]).toEqual([scene, true, [], []]);
    }
    expect(pills()).not.toContain("Installed");
    // unread with projects present: project-harness-pi is shown as Not read yet and disabled
    await begin({ ...NOTHING, projects: SEEN.projects, sessions: SEEN.sessions, desk: SEEN.desk, start: undefined, tools: undefined, usage: undefined });
    await open("project");
    expect([hint("project-harness-pi"), disabled("project-harness-pi-set")]).toEqual(["Not read yet", true]);
    // read, and there is none
    await begin({ settings: { ...SETTINGS, accounts: [], memory_links: [] } }, []);
    await open("harnesses/claude");
    expect([texts().includes("Not read yet"), named("SettingRow", "claude-projects")[0].args[1], hint("claude-flags")]).toEqual([false, "None yet", "None"]);
    await open("harnesses/rules");
    expect(named("SettingRow", "overlay-new")[0].args[1]).toBe("No overlays yet");
  });

  test("only the actions offered now can change harnesses, the project, Atlas or jobs", async () => {
    choosing({ harness: "claude", project: "prj_1", account: "Work", model: "m" });
    for (const scene of SCENES) {
      await open(scene);
      if (scene.startsWith("harnesses/")) view.set(cx, { unfolded: `${scene.slice(10)}-account-1` });
      const offered = live();
      show({ actions: { can: ["view.focus"] } });
      await settle();
      expect([scene, offered.length > 0, live()]).toEqual([scene, true, []]);
      show({ actions: SEEN.actions });
      await settle();
      expect(live()).toEqual(offered);
    }
    await open("project");
    show({ actions: { can: ["view.focus", "agent.start"] } });
    await settle();
    expect([disabled("project-start-claude-go"), disabled("project-harness-claude-set"), disabled("project-pi-settings-open")]).toEqual([false, true, true]);
  });

  test("while the core is not connected, or has not answered, nothing can be changed", async () => {
    choosing({ harness: "claude", project: "prj_1", account: "Work", model: "m" });
    for (const scene of SCENES) {
      await open(scene);
      if (scene.startsWith("harnesses/")) view.set(cx, { unfolded: `${scene.slice(10)}-account-1` });
      expect([scene, live().length > 0]).toEqual([scene, true]);
      setUi({ core: { state: "offline" } });
      await settle();
      expect([scene, live().filter((id) => !/^project-file/.test(id))]).toEqual([scene, []]); // (those are of the instructions)
      setUi({ core: { state: "connected" } });
      await settle();
    }
    // a second press can't be from before the first
    await open("project");
    core.on("agent.configure", () => LATER);
    await press("project-harness-claude-model-default");
    expect([disabled("project-harness-claude-account-default"), disabled("project-harness-claude-set"), disabled("memory-prj_2-linked")]).toEqual([true, true, true]);
    core.finish(core.running("agent.configure"), { change: "chg_1" });
    await settle();
    expect([changes().length, disabled("project-harness-claude-set")]).toEqual([1, false]);
    // inline edits in Atlas/Jobs also wait while a save is in flight
    await open("atlas/Jobs");
    core.on("job.set_limits", () => LATER);
    await save("day", "9");
    expect(named("InlineEditRow")).toEqual([]);
    core.finish(core.running("job.set_limits"), {});
    await settle();
    expect(named("InlineEditRow").length).toBeGreaterThan(0);
  });

  test("a refusal stays with its form, a late one leaves what was typed since, and a no is none", async () => {
    await open("harnesses/codex");
    core.on("agent.configure", () => refuse("not_permitted", "No such flag"));
    await press("codex-flags-set");
    await fill({ flags: "--first" });
    expect([view.dialog.is_open(), view.problem, field("flags").value(), toasts]).toEqual([true, "No such flag", "--first", []]);
    core.on("agent.configure", () => LATER);
    await fill({ flags: "--first" });
    field("flags").set_value("--second");
    core.finish(core.running("agent.configure"), refuse("busy", "Not now"));
    await settle();
    expect([view.dialog.is_open(), field("flags").value(), view.problem, toasts]).toEqual([true, "--second", "", [["Not now", "danger"]]]);
    view.dialog.dismiss();
    await settle();
    await open("harnesses/codex");
    core.asksFirst("agent.install", "It runs a command.");
    view.set(cx, { harness: "copilot" });
    await press("copilot-install-go");
    core.userAnswersAll(false);
    await settle();
    expect([toasts, view.shell.is_open()]).toEqual([[], true]);
  });

  test("closed while the agents are looked for again, it does not take the focus back", async () => {
    core.on("project.rescan", () => LATER);
    await open("harnesses/pi");
    await press("pi-again");
    await escape();
    core.finish(core.running("project.rescan"), {});
    await settle();
    expect([focuses(), view.shell.is_open()]).toEqual([[""], false]);
  });

  test("each switch is on one of them, once, and all that is found is there to be marked, whatever the core has", async () => {
    const seen: string[] = [];
    for (const scene of SCENES) (await open(scene), seen.push(...ids()));
    for (const id of Object.keys(SWITCHES).filter((id) => MOVED.includes(placeFor(id)?.page))) expect([id, seen.filter((one) => one === `${id}-switch`).length]).toEqual([id, 1]);
    for (const [name, views] of [["all", {}], ["nothing yet", { ...NOTHING, start: undefined, tools: undefined, usage: undefined, projects: SEEN.projects, sessions: SEEN.sessions, desk: SEEN.desk }]] as const) {
      await begin(views);
      await open();
      for (const one of index().filter(({ id, place }: { id: string; place: string }) => id && MOVED.includes(place.split(".")[0]))) {
        view.go(cx, one);
        expect([name, one.id, marked().length]).toEqual([name, one.id, 1]);
      }
    }
  });

  test("ids are said once, and a state is drawn in one place, also in each form", async () => {
    const check = (where: string) => {
      const [said, states] = [ids(), draw().flatMap((one) => [one.args, ...one.calls.map((call) => call.args)].flat()).filter((given) => STATES.includes(given?.kind))];
      expect([where, said.filter((id, i) => said.indexOf(id) !== i), states.filter((one, i) => states.indexOf(one) !== i).length]).toEqual([where, [], 0]);
    };
    for (const scene of SCENES) {
      await open(scene);
      if (scene.startsWith("harnesses/")) view.set(cx, { unfolded: `${scene.slice(10)}-account-1` });
      check(scene);
      for (const id of ids().filter((id) => /-(set|add|rename|template)$/.test(id))) {
        await press(id);
        expect([id, view.form !== null, view.form?.fields.every(({ state }: any) => state)]).toEqual([id, true, true]);
        check(id);
        view.dialog.dismiss();
        await settle();
      }
    }
  });

  test("whatever is pressed is a command that the core takes", async () => {
    choosing({ harness: "claude", project: "prj_1", account: "Work", model: "m" }, { harness: "claude", project: "prj_99", flag_count: 1 });
    const types = new Set<string>();
    const given: Record<string, (one: Drawn) => unknown[]> = { on_click: () => [{}, cx], on_change: (one) => [one.component === "Select" ? one.args[0].options.at(-1).value : true, cx], on_select: () => [1, cx], on_save: () => ["5", cx] };
    const handlers = () => {
      const drawn = draw(), rail = new Set(drawn.find(({ component }) => component === "ListDetailShell")!.calls.filter(({ name }) => name === "row").flatMap(({ args }) => all(args[0])));
      return drawn.filter((one) => !rail.has(one) && !last(one, "disabled")).flatMap((one) => one.calls.filter(({ name }) => given[name]).map(({ name, args }) => () => args[0](...given[name](one))));
    };
    const reach = async (scene: string) => (await open(scene), scene.startsWith("harnesses/") && view.set(cx, { unfolded: `${scene.slice(10)}-account-1` }));
    for (const scene of SCENES) {
      await reach(scene);
      for (let i = 0, count = handlers().length; i < count; i++) {
        await reach(scene);
        expect(typeof handlers()[i]()?.then).toBe("undefined"); // the runtime takes no promise from a callback
        await settle(); // (fails for a command that the protocol doesn't have)
        if (view.sure.is_open()) await sure();
        if (view.form) await fill(Object.fromEntries(view.form.fields.filter(({ state, kind }: any) => kind === "text" && !state.value()).map(({ key }: { key: string }) => [key, "/x"])));
        for (const { type } of changes()) types.add(type);
        await escape();
      }
    }
    expect([...types].sort()).toEqual([
      "agent.account.add", "agent.account.remove", "agent.account.rename", "agent.account.set_default", "agent.configure", "agent.install", "agent.rule.approve", "agent.rule.reject", "agent.rule.remove", "agent.rule.set", "agent.start",
      "atlas.set_model", "atlas.set_name", "file.open", "file.reveal_outside", "job.pause", "job.set_limits", "memory.link_projects", "memory.set_enabled", "memory.set_retention", "project.rescan", "usage.set_sources",
    ]);
  });
});
