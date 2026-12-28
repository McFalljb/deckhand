// Harnesses: which coding agents are here, each on a tab of its own: how it is installed and starts, its
// accounts, and what a project chose otherwise. And the rules that are proposed for their setup.

import { Icon, IconButton, Row, Stack, Text } from "deckhand-ui";
import { toast } from "deckhand";
import { HARNESSES, SIGN_IN, described, effortOf, facts, harnessName, plural, titled } from "./model.js";
import { act, beside, button, columns, dim, group, hero, lead, line, note, option, pill, row, said, spot, toggle, wide } from "./parts.js";
import { SWITCHES, setting } from "./switches.js";

/** @typedef {import("./main.js").default} Settings */
/** @typedef {import("gpui-kit").Context} Context */
/** @typedef {import("../../lib/protocol.gen.js").Command} Command */
/** @typedef {import("../../lib/protocol.gen.js").AccountRow} AccountRow */
/** @typedef {import("../../lib/protocol.gen.js").AgentRuleRow} AgentRuleRow */
/** @typedef {import("../../lib/protocol.gen.js").HarnessChoice} HarnessChoice */
/** @typedef {import("../../lib/protocol.gen.js").ProjectId} ProjectId */
/** @typedef {import("../../lib/protocol.gen.js").Place} Place */
/** What can be chosen of a harness. @typedef {"account" | "model" | "thinking" | "fallback" | "flags" | "skip_permissions"} Chosen */
/** @typedef {Partial<Record<Chosen, string>>} Choices */
/** @typedef {ReturnType<typeof shownOf>} Harness */

/** The switch of those that can be told to ask nobody. */
const SKIPS = { claude: "claude_skip_permissions", codex: "codex_full_access" };
const METHODS = [["oauth-personal", "Google account"], ["oauth-business", "Google Workspace"], ["gemini-api-key", "Gemini API key"], ["agent-platform", "Agent platform"]];
const quiet = /** @type {const} */ ({ variant: "ghost" });
const UNREAD = "Not read yet";

/** Antigravity goes by the name of its program here, and by its own in the core. */
const coreId = (/** @type {string} */ id) => (id === "agy" ? "antigravity" : id);
export const pageId = (/** @type {string} */ harness) => (harness === "antigravity" ? "agy" : harness);

/** What there is without the empty ones: a field that is left out is the default. */
const given = (/** @type {Record<string, string>} */ values) => Object.fromEntries(Object.entries(values).filter(([, value]) => value));


/** All that the core shows of a harness, by its id here. What was not read yet is `undefined`. @param {Settings} v @param {string} id */
export function shownOf({ views: { settings, start, tools, usage, status } }, id) {
  const harness = coreId(id);
  const its = (/** @type {{ harness: string }} */ one) => one.harness === harness;
  const now = start?.everywhere.find(its);
  const chosen = settings?.choices.filter(its);
  return {
    id,
    harness,
    now,
    about: tools?.harnesses.find(its),
    accounts: settings?.accounts.filter(its),
    usage: usage?.rows.find((one) => its(one) && (!one.account || one.account === now?.account)),
    /** A newer one is there than some of its tabs run. */
    newer: status?.offers.some((one) => its(one) && one.offer === "version") === true,
    everywhere: chosen && (chosen.find(({ project }) => !project) ?? /** @type {HarnessChoice} */ ({ harness })),
    projects: chosen?.filter(({ project }) => project),
    /** Why the projects' choices can't be read. */
    problem: settings?.choices_problem ?? "",
  };
}

/** @param {Harness} h */
const signedOut = ({ accounts, usage }) => (accounts?.find(({ is_default }) => is_default)?.signed_in ?? usage?.state.kind !== "signed_out") === false;

/** How a harness is, as a pill: its tone and words. @param {Settings} v @param {Harness} h @returns {Parameters<typeof pill>[0]} */
export function stateOf(v, h) {
  if (!h.now) return ["neutral", v.views.start ? "Not available yet" : UNREAD];
  if (h.now.state === "looking") return ["info", "Checking…"];
  if (h.now.state === "missing") return ["neutral", "Not installed"];
  if (h.now.state === "too_old") return ["warning", "Update needed"];
  return signedOut(h) ? ["warning", "Signed out"] : ["success", "Installed"];
}

// ---- what is chosen, and how that is sent ----

/** What can be chosen, its name, and what it is when nobody chose. @param {string} id @returns {[Chosen, string, string][]} */
const fieldsOf = (id) => [
  ...(HARNESSES[id].accounts ? [/** @type {[Chosen, string, string]} */ (["account", "Account", "Your shell's account"])] : []),
  ["model", "Model", "Its own default"],
  ["thinking", effortOf(id), "Its own default"],
  ["fallback", "Fallback model", "None"],
  ["flags", "Launch options", "None"],
  ...(SKIPS[id] ? [/** @type {[Chosen, string, string]} */ (["skip_permissions", "Permissions", "It asks"])] : []),
];
const ASKS = { yes: "Never asks", no: "It asks" };

/** A choice as a form has it: "" is none. @param {HarnessChoice | undefined} choice @returns {Required<Choices>} */
const textsOf = ({ account = "", model = "", thinking = "", fallback = "", flags = "", skips_permissions } = /** @type {HarnessChoice} */ ({})) => ({ account, model, thinking, fallback, flags, skip_permissions: skips_permissions === undefined ? "" : skips_permissions ? "yes" : "no" });

/** Whether it chose this itself. (How many flags there are is told also where they aren't.) @param {HarnessChoice | undefined} choice @param {Chosen} field */
const chose = (choice, field) => textsOf(choice)[field] !== "" || (field === "flags" && choice?.flag_count > 0);
const choseAny = (/** @type {string} */ id, /** @type {HarnessChoice} */ choice) => fieldsOf(id).some(([field]) => chose(choice, field));

/** The commands for what was `changed` of a choice, a setting to each. The model and the thinking are one, so the one that was not changed is said as it is `now`. @param {Harness} h @param {Place} place @param {HarnessChoice | undefined} now @param {Choices} changed @returns {Command[]} */
function configure({ harness }, place, now, changed) {
  const { account, model, thinking, fallback, flags, skip_permissions } = { ...textsOf(now), ...changed };
  const sets = /** @type {Record<Chosen, import("../../lib/protocol.gen.js").HarnessSetting>} */ ({
    account: { kind: "account", ...given({ account }) },
    model: { kind: "model", ...given({ model, thinking }) },
    fallback: { kind: "fallback", ...given({ model: fallback }) },
    flags: { kind: "flags", ...given({ flags }) },
    skip_permissions: { kind: "skip_permissions", ...(skip_permissions && { on: skip_permissions === "yes" }) },
  });
  const kinds = new Set(Object.keys(changed).map((field) => (field === "thinking" ? "model" : field)));
  return [...kinds].map((kind) => ({ type: "agent.configure", harness, set: sets[kind], place }));
}

/** What a project chose, as it is when it is asked for. @param {Settings} v @param {string} id @param {ProjectId} project */
const choiceOf = (v, id, project) => shownOf(v, id).projects?.find((one) => one.project === project);

/** Gives a project the default again, for some of what it chose. @param {Settings} v @param {Context} cx @param {Harness} h @param {ProjectId} project @param {Chosen[]} fields */
const free = (v, cx, h, project, fields) => v.do(cx, configure(h, { project }, choiceOf(v, h.id, project), Object.fromEntries(fields.map((field) => [field, ""]))));
/** @param {Settings} v @param {Context} cx @param {Harness} h @param {HarnessChoice} own */
const freeAll = (v, cx, h, own) => free(v, cx, h, own.project, fieldsOf(h.id).map(([field]) => field).filter((field) => chose(own, field)));

/** What the user is told before a harness asks them less: what of its options has it do that. When in doubt it does. */
const WEAKENS = {
  claude: /^--((allow-)?dangerously-skip-permissions(?!=false$)|permission-mode|allowed-?tools|permission-prompt-tool|settings)\b/i,
  codex: /^(--(full-auto|yolo|dangerously-bypass-\S*|sandbox|ask-for-approval|config|profile)\b|-[sacp])/i,
  agy: /^--(dangerously-skip-permissions(?!=false$)|mode)\b/i,
  copilot: /^--(yolo|allow-|no-sandbox)/i,
};
const WARNS = "It can then run commands and change files without asking you first.";
/** @param {string} id @param {Choices} values */
const warnOf = (id, { flags = "", skip_permissions }) => (skip_permissions === "yes" || flags.split(/[\s"']+/).some((flag) => WEAKENS[id]?.test(flag)) ? WARNS : "");

/** The switch that has a harness ask nobody: the core takes the user's word for it, so it is said here first. @param {Settings} v @param {string} id */
function skips(v, id) {
  const { label, hint } = described(id);
  const { request, now, lacks } = SWITCHES[id];
  const turn = (/** @type {boolean} */ on, /** @type {Context} */ cx) => (on ? v.confirm(cx, { title: `${label}?`, message: `${WARNS} Tabs you start only, never an agent's.`, label: "Never ask", command: request(true) }) : v.do(cx, request(false)));
  return row(id, label, facts(lacks(v.views), hint), toggle(`${id}-switch`, now(v.views), turn, !v.may(request(true).type) || lacks(v.views) !== ""));
}

// ---- accounts ----

/** @param {Settings} v @param {Context} cx @param {string} id */
function askAccount(v, cx, id) {
  const harness = coreId(id);
  const whole = (/** @type {string} */ folder) => (!folder || folder.startsWith("/") ? "" : "Give the whole path, from /.");
  if (id !== "agy") {
    return v.ask(cx, {
      title: `Add a ${harnessName(id)} account`,
      description: "An account is a config folder of its own. Deckhand keeps the folder and the name, never a password.",
      submit: "Add account",
      fields: [
        { key: "dir", label: "Folder", hint: `One that is there, such as /Users/you/.${id}-work.`, folder: true },
        { key: "label", label: "Name", hint: "Leave it empty to take the folder's.", optional: true },
      ],
      check: ({ dir }) => whole(dir),
      run: ({ dir, label }) => ({ type: "agent.account.add", harness, folder: dir, ...given({ label }) }),
    });
  }
  v.ask(cx, {
    title: "Add an Antigravity account",
    description: "Choose a folder or name a new profile. For Google, run /antigravity login <name> in a pi tab after adding the account.",
    submit: "Add account",
    fields: [
      { key: "dir", label: "Profile folder", hint: "Leave blank to create a new profile.", optional: true, folder: true },
      { key: "method", label: "Sign in with", kind: "choice", value: METHODS[0][0], options: METHODS },
      { key: "label", label: "Name", hint: "As it is shown in lists. A new profile needs one.", optional: true },
      { key: "gcp_project", label: "Google Cloud project", hint: "For Google Workspace.", optional: true },
      { key: "gcp_location", label: "Google Cloud location", hint: "For Google Workspace.", optional: true },
    ],
    check: ({ dir, label, method, gcp_project, gcp_location }) => {
      if (!dir && !label) return "Give a folder, or the name of a new profile.";
      const problem = whole(dir);
      if (problem || method !== "oauth-business") return problem;
      if (!gcp_project && !gcp_location) return "Enter the Google Cloud project and location.";
      if (!gcp_project) return "Enter the Google Cloud project.";
      return gcp_location ? "" : "Enter the Google Cloud location.";
    },
    run: ({ dir, label, method, gcp_project, gcp_location }) => ({ type: "agent.account.add", harness, ...given({ folder: dir, label }), sign_in: { method, ...given({ cloud_project: gcp_project, cloud_location: gcp_location }) } }),
  });
}

/** Starts a session with an account in the project on screen, or in one that is asked for. @param {Settings} v @param {Context} cx @param {Harness} h @param {string} account */
function startWith(v, cx, { id, harness }, account, said = "") {
  const start = (/** @type {ProjectId} */ project) => /** @type {const} */ ({ type: "agent.start", harness, place: { kind: "session", project }, account });
  const started = () => {
    v.leave();
    if (said) toast(said);
  };
  const here = v.projectOf(v.planTarget.id);
  if (here) return v.do(cx, start(here.id), started);
  const projects = v.localProjects();
  if (projects.length === 0) return toast("Add a project first: a session works in one", "warning");
  v.ask(cx, {
    title: `Start ${harnessName(id)} with ${account || "this account"}`,
    submit: "Start session",
    fields: [{ key: "project", label: "Project", kind: "choice", value: projects[0].id, options: projects.map(({ id, name }) => [id, name]) }],
    run: ({ project }) => start(/** @type {ProjectId} */ (project)),
    then: started,
  });
}

/** @param {Settings} v @param {ProjectId} project */
const projectName = (v, project) => (!v.views.projects ? UNREAD : v.views.projects[project]?.name ?? "A project that is gone");

/** @param {Settings} v @param {Harness} h @param {AccountRow} one @param {number} i */
function accountRow(v, h, { account, method, models, problem, folder, signed_in, can_remove, is_default }, i) {
  const { harness } = h;
  const id = `${h.id}-account-${i}`;
  const name = account || "Default";
  const open = v.unfolded === id;
  const own = h.projects.filter((project) => project.account === account);
  const last = h.projects.filter((project) => !project.account && project.last_account === account);
  const remove = (/** @type {Context} */ cx) =>
    v.confirm(cx, { title: `Remove ${name}?`, message: `${harnessName(h.id)} no longer starts with this account here. Its folder stays where it is.`, label: "Remove", command: { type: "agent.account.remove", harness, account } });
  const rename = (/** @type {Context} */ cx) =>
    v.ask(cx, {
      title: `Rename ${name}`,
      submit: "Rename",
      fields: [{ key: "label", label: "Name", hint: "Leave it empty to go back to its folder's name.", value: account, optional: true }],
      run: ({ label }) => ({ type: "agent.account.rename", harness, account, label }),
    });
  const login = `/antigravity login ${account}`;
  const gone = { disabled: Boolean(problem) };
  return [
    row(
      id,
      name,
      facts(method, models > 0 && plural(models, "model"), problem, !can_remove && "Your shell's account, which stays", own.length > 0 && `${plural(own.length, "project")} ${own.length === 1 ? "has" : "have"} it chosen`),
      beside(
        problem ? pill(["danger", "Unavailable"]) : signed_in !== undefined && pill(signed_in ? ["neutral", "Signed in"] : ["warning", "Signed out"]),
        is_default ? pill(["success", "In use"]) : act(v, "agent.account.set_default", `${id}-use`, "Use", (cx) => v.do(cx, { type: "agent.account.set_default", harness, account }), gone),
        button(`${id}-more`, open ? "Less" : "More", (cx) => v.unfold(id, cx), quiet),
      ),
    ),
    open &&
      wide(
        folder && Text.new(folder).size("sm").ink("muted").mono().truncate(),
        last.length > 0 && note(`Used last in ${last.map(({ project }) => projectName(v, project)).join(", ")}.`),
        line(
          h.id !== "agy" && act(v, "agent.start", `${id}-sign-in`, "Sign in…", (cx) => startWith(v, cx, h, account, SIGN_IN[h.id]), gone),
          act(v, "agent.start", `${id}-start`, "Start tab with this account", (cx) => startWith(v, cx, h, account), gone),
          h.id === "agy" &&
            button(`${id}-login`, `Copy ${login}`, (cx) => {
              cx.write_to_clipboard(login);
              toast("Copied: paste it in a pi tab to sign in");
            }),
          folder && !problem && act(v, "file.reveal_outside", `${id}-reveal`, "Reveal in Finder", (cx) => v.do(cx, { type: "file.reveal_outside", path: folder }), quiet),
          act(v, "agent.account.rename", `${id}-rename`, "Rename…", rename, quiet),
          can_remove && act(v, "agent.account.remove", `${id}-remove`, "Remove…", remove, { ...quiet, disabled: own.length > 0 || Boolean(h.problem) }), // (whose it is isn't known then)
        ),
        can_remove && own.length > 0 && note("These projects have it chosen. Give them the default first, then it can be removed.", "warning"),
        own.map(({ project }) => line(Text.new(projectName(v, project)).flex_1().min_w_0().truncate(), act(v, "agent.configure", `${id}-free-${project}`, "Use default", (cx) => free(v, cx, h, project, ["account"]), quiet))),
        own.length > 1 && line(act(v, "agent.configure", `${id}-free-all`, "Use default in all of them", (cx) => v.do(cx, own.flatMap((one) => configure(h, { project: one.project }, one, { account: "" }))))),
      ),
  ];
}

/** @param {Settings} v @param {Harness} h */
const accounts = (v, h) =>
  group(
    "Accounts",
    "New sessions start with the one in use, unless their project chose another.",
    h.accounts ? h.accounts.map((account, i) => accountRow(v, h, account, i)) : said(UNREAD),
    spot(`${h.id}_accounts`, row(`${h.id}-account-new`, "Another account", "Deckhand keeps its folder and its name, never a password.", act(v, "agent.account.add", `${h.id}-account-add`, "Add account…", (cx) => askAccount(v, cx, h.id), { disabled: !h.accounts }))),
  );

// ---- how a harness starts ----

const listed = (/** @type {string[][]} */ options, /** @type {string} */ value) => (value === "" || options.some(([own]) => own === value) ? options : [...options, [value, value]]);

/** The fields for the model, how much it thinks, and what it goes on with, as they are now. One that names its models has a list, another takes the name it is given. @param {Harness} h @param {Choices} now @param {Choices} inherit */
function modelFields(h, now, inherit) {
  const names = (h.about?.models ?? []).map((model) => [model, model]);
  const choice = /** @type {const} */ ("choice");
  const typed = (/** @type {string} */ none) => `As ${harnessName(h.id)} itself names it. Empty: ${none}.`;
  const limit = "What it goes on with when the account's limit is reached.";
  return [
    names.length > 0
      ? { key: "model", label: "Model", kind: choice, value: now.model, options: listed([["", inherit.model], ...names], now.model), optional: true }
      : { key: "model", label: "Model", hint: typed(inherit.model), value: now.model, optional: true },
    { key: "thinking", label: effortOf(h.id), kind: choice, value: now.thinking, options: listed([["", inherit.thinking], ...HARNESSES[h.id].levels.map((level) => [level, titled(level)])], now.thinking), optional: true },
    names.length > 0
      ? { key: "fallback", label: "Fallback model", hint: limit, kind: choice, value: now.fallback, options: listed([["", inherit.fallback], ...names], now.fallback), optional: true }
      : { key: "fallback", label: "Fallback model", hint: `${limit} ${typed(inherit.fallback)}`, value: now.fallback, optional: true },
  ];
}

/** Only what is not as it was when the form opened. @param {Choices} values @param {Choices} before @returns {Choices} */
const changedOf = (values, before) => Object.fromEntries(Object.entries(values).filter(([field, value]) => value !== before[field]));

/** The model, the thinking and the fallback of every project. @param {Settings} v @param {Context} cx @param {Harness} h */
function askModel(v, cx, h) {
  let before = textsOf(h.everywhere);
  v.ask(cx, {
    title: `${harnessName(h.id)}'s default model`,
    description: "For every project that has no choice of its own.",
    submit: "Save",
    fields: modelFields(h, before, { model: "Its own default", thinking: "Its own default", fallback: "None" }),
    run: (values) => configure(h, { default: true }, shownOf(v, h.id).everywhere, changedOf(values, before)),
    saved: (values) => (before = { ...before, ...values }),
  });
}

/** @param {Settings} v @param {Context} cx @param {Harness} h */
function askFlags(v, cx, h) {
  const { flags = "", flag_count = 0 } = h.everywhere;
  v.ask(cx, {
    title: `${harnessName(h.id)}'s launch options`,
    description: `They go before a tab's own options and replace the ones saved here.${flag_count > 0 && !flags ? " What is saved is not shown here." : ""}`,
    submit: "Save",
    fields: [{ key: "flags", label: "Options", hint: "One line, as in a shell. Empty is none.", value: flags, optional: true }],
    warn: (values) => warnOf(h.id, values),
    run: ({ flags }) => configure(h, { default: true }, h.everywhere, { flags }),
  });
}

/** @param {Settings} v @param {Harness} h */
function starts(v, h) {
  const { everywhere } = h;
  const { model, thinking, fallback } = textsOf(everywhere);
  const id = SKIPS[h.id];
  const flags = everywhere?.flag_count ?? 0;
  return group(
    "Defaults",
    "For new tabs of every project. The ones that run keep what they started with.",
    row(`${h.id}-model`, `Model and ${effortOf(h.id).toLowerCase()}`, everywhere ? facts(model || "Its own default model", thinking && `${effortOf(h.id)}: ${titled(thinking)}`, fallback && `Then ${fallback}`) : UNREAD, act(v, "agent.configure", `${h.id}-model-set`, "Change…", (cx) => askModel(v, cx, h), { disabled: !everywhere })),
    spot(`${h.id}_default_flags`, row(`${h.id}-flags`, "Launch options", !everywhere ? UNREAD : flags > 0 ? `${plural(flags, "option")} saved` : "None", act(v, "agent.configure", `${h.id}-flags-set`, "Set…", (cx) => askFlags(v, cx, h), { disabled: !everywhere }))),
    id && skips(v, id),
    h.id === "claude" && [setting(v, "claude_usage_statusline"), setting(v, "claude_usage_background")],
  );
}

// ---- what a project chose ----

/** What a field is in a project now, and what decided that. @param {Harness} h @param {HarnessChoice | undefined} own @param {Chosen} field @returns {[string, string]} */
function comesFrom(h, own, field) {
  const flags = (/** @type {HarnessChoice | undefined} */ choice) => choice?.flags || plural(choice?.flag_count ?? 0, "option"); // (elsewhere they are only counted)
  const text = (/** @type {HarnessChoice | undefined} */ choice) => (field === "flags" ? flags(choice) : field === "thinking" ? titled(choice.thinking) : field === "skip_permissions" ? ASKS[textsOf(choice)[field]] : choice[field]);
  if (chose(own, field)) return [text(own), "This project"];
  if (chose(h.everywhere, field)) return [text(h.everywhere), "Global default"];
  if (field === "account" && own?.last_account) return [own.last_account, "Last used"];
  return [(field === "account" || field === "model" ? h.now?.[field] : "") || "", "Harness"];
}

/** Asks for a project's own choices, each as it is now; empty follows the default. Only what was changed is sent. @param {Settings} v @param {Context} cx @param {Harness} h @param {{ id: ProjectId, name: string }} project */
function askProject(v, cx, h, { id: project, name }) {
  const own = choiceOf(v, h.id, project);
  let before = textsOf(own);
  const follow = (/** @type {Chosen} */ field, none = "its own") => `Use default (${comesFrom(h, own && { harness: own.harness, last_account: own.last_account }, field)[0] || none})`;
  const gone = before.account !== "" && !h.accounts.some(({ account }) => account === before.account);
  const lost = (/** @type {string} */ account) => gone && account === before.account ? true : Boolean(h.accounts.find((one) => one.account === account)?.problem);
  const all = [...h.accounts.map(({ account }) => account), ...(gone ? [before.account] : [])];
  v.ask(cx, {
    title: `${harnessName(h.id)} in ${name}`,
    description: "New tabs use these choices instead of the global defaults. Leave a field empty to inherit its default.",
    submit: "Save",
    fields: [
      ...(HARNESSES[h.id].accounts
        ? [{ key: "account", label: "Account", kind: /** @type {const} */ ("choice"), value: before.account, options: [["", follow("account", "your shell's")], ...all.map((account) => [account, lost(account) ? `${account} (unavailable)` : account || "Default"])], optional: true }]
        : []),
      ...modelFields(h, before, { model: follow("model"), thinking: follow("thinking"), fallback: follow("fallback", "none") }),
      ...(SKIPS[h.id] ? [{ key: "skip_permissions", label: "Permissions", kind: /** @type {const} */ ("choice"), value: before.skip_permissions, options: [["", follow("skip_permissions", "it asks")], ["no", ASKS.no], ["yes", ASKS.yes]], optional: true }] : []),
      { key: "flags", label: "Launch options", hint: `One line, as in a shell. Empty follows the default.${own?.flag_count > 0 && !own.flags ? " What is saved is not shown here." : ""}`, value: before.flags, optional: true },
    ],
    check: ({ account }) => (account && account !== before.account && lost(account) ? "That account's folder is gone: choose another." : ""),
    warn: (values) => facts(
      values.account && values.account === before.account && lost(values.account) && "The saved account is unavailable. Choose another account or use the default.",
      warnOf(h.id, values),
    ),
    run: (values) => configure(h, { project }, choiceOf(v, h.id, project), changedOf(values, before)),
    saved: (values) => (before = { ...before, ...values }),
  });
}

/** What a harness starts with in a project, why, and the way back to the default, all of it or one field. @param {Settings} v @param {Harness} h @param {{ id: ProjectId, name: string }} project @param {string} id */
export function projectChoices(v, h, project, id) {
  const own = h.projects?.find((one) => one.project === project.id);
  const has = own && choseAny(h.id, own);
  const why = !h.projects ? UNREAD : h.problem ? "Could not be read" : "";
  return [
    row(
      id,
      harnessName(h.id),
      why || (has ? "Has choices of its own." : "Follows the defaults."),
      beside(!why && has && act(v, "agent.configure", `${id}-reset`, "Reset", (cx) => freeAll(v, cx, h, own), quiet), act(v, "agent.configure", `${id}-set`, "Change…", (cx) => askProject(v, cx, h, project), { disabled: why !== "" })),
    ),
    !why &&
      wide(
        fieldsOf(h.id).map(([field, name, none]) => {
          const [value, source] = comesFrom(h, own, field);
          return line(
            dim(name).w(104).flex_none(),
            Text.new(value || none).size("sm").wrap().flex_1().flex_basis(104).min_w_0(),
            pill([source === "This project" ? "info" : "neutral", source]),
            chose(own, field) && act(v, "agent.configure", `${id}-${field}-default`, "Use default", (cx) => free(v, cx, h, project.id, [field]), quiet),
          );
        }),
      ),
  ];
}

/** The projects a harness starts otherwise in. Each is changed in its own settings; one that has none there is only given back the default. @param {Settings} v @param {Harness} h */
function projects(v, h) {
  const why = !h.projects || !v.views.projects ? UNREAD : h.problem ? "Could not be read" : "";
  const own = why ? [] : h.projects.filter((choice) => choseAny(h.id, choice));
  const ownOf = (/** @type {HarnessChoice} */ choice) => facts(...fieldsOf(h.id).filter(([field]) => chose(choice, field)).map(([field, name]) => `${name}: ${comesFrom(h, choice, field)[0]}`));
  const first = v.projectOf(v.current.id) ?? v.localProjects()[0];
  return group(
    "Projects that differ",
    "Every other project follows the defaults above.",
    own.map((choice) => {
      const id = `${h.id}-project-${choice.project}`;
      const name = projectName(v, choice.project);
      return row(
        id,
        name,
        ownOf(choice),
        v.projectOf(choice.project)
          ? button(`${id}-open`, "Open", (cx) => v.pickProject(choice.project, cx), { tip: `Settings of ${name}` })
          : act(v, "agent.configure", `${id}-reset`, "Reset", (cx) => freeAll(v, cx, h, choice), quiet),
      );
    }),
    row(`${h.id}-projects`, why || (own.length > 0 ? "Another project" : "None yet"), "", beside(first && button(`${h.id}-projects-open`, "Project settings…", (cx) => v.pickProject(first.id, cx), quiet))),
  );
}

// ---- installing ----

/** What is left to do before a harness can be used, or to have the newest: the id, what it is, and the command for it. @param {Harness} h @returns {[string, string, string][]} */
export function steps(h) {
  if (!h.now || h.now.state === "looking") return [];
  const { state, needs = "", install } = h.now;
  const command = install?.command ?? "";
  /** @type {[string, string, string][]} */
  const left = [];
  if (state === "missing") left.push(["install", facts("Install it", needs), command]);
  else if (state === "too_old") left.push(["version", facts("Update it: this version is too old for Deckhand", needs), command]);
  else if (install?.update) left.push(["version", "A newer version is there", command]);
  if (state === "missing" || signedOut(h)) left.push(["sign-in", SIGN_IN[h.id], ""]);
  return left;
}

/** @param {Settings} v @param {Harness} h */
function setUp(v, h) {
  const { id: harness, now } = h;
  const version = h.about?.version;
  const install = now?.install;
  return group(
    "",
    "",
    hero(
      `${harness}_status`,
      { icon: HARNESSES[harness].icon, title: harnessName(harness), about: now ? facts(version && `Version ${version}`, h.usage?.plan, now.account && `Account: ${now.account}`, install?.copy) : stateOf(v, h)[1] },
      IconButton.new(`${harness}-again`, "refresh-cw", "Check again").disabled(!v.may("project.rescan")).on_click((_, cx) => void v.do(cx, { type: "project.rescan" })),
      install?.runs_here &&
        act(v, "agent.install", `${harness}-install-go`, `${install.update ? "Update" : "Install"} ${harness}…`, (cx) => v.do(cx, { type: "agent.install", harness: h.harness, action: install.update ? "update" : "install", item: install.item, target: install.target, command: install.command }, () => v.leave()), { variant: "primary", tip: `Runs in a tab: ${install.command}` }),
      h.newer && act(v, "agent.restart", `${harness}-restart-go`, "Restart tabs", (cx) => v.do(cx, { type: "agent.restart", which: { kind: "changed", harness: h.harness, offer: "version" } }), { tip: "After an update: restarts the tabs that run an older one" }),
    ),
    steps(h).map(([step, text, command]) =>
      row(`${harness}-step-${step}`, text, command, beside(command && button(`${harness}-step-${step}-copy`, "Copy command", (cx) => cx.write_to_clipboard(command)), pill(["warning", "To do"]))),
    ),
  );
}

// ---- rules for their setup ----

/** Whose setup takes rules. */
const RULED = ["claude", "pi", "codex"];

/** A rule is never changed: another is made, from the words of one there is when `now` is given. @param {Settings} v @param {Context} cx @param {AgentRuleRow} [now] */
const askRule = (v, cx, now) =>
  v.ask(cx, {
    title: now ? `New overlay from ${facts(harnessName(pageId(now.harness)), now.row)}` : "New overlay",
    description: `Changes how Deckhand installs, updates or checks one row of an agent's setup. A minimum version can only go up.${now ? " The one it starts from stays as it is." : ""}`,
    submit: "Save as new overlay",
    fields: [
      { key: "harness", label: "Agent", kind: "choice", value: now?.harness ?? "pi", options: listed(RULED.map((id) => [id, harnessName(id)]), now?.harness ?? "") },
      { key: "row_id", label: "Row", hint: "Its id in the setup, such as claude or pi-subagents.", value: now?.row ?? "" },
      { key: "min_version", label: "At least version", value: now?.min_version ?? "", optional: true },
      { key: "install_cmd", label: "Install command", value: now?.install ?? "", optional: true },
      { key: "update_cmd", label: "Update command", value: now?.update ?? "", optional: true },
    ],
    check: ({ min_version, install_cmd, update_cmd }) => (min_version || install_cmd || update_cmd || now?.status.length > 0 ? "" : "Give a version or a command."),
    run: ({ harness, row_id: row, min_version, install_cmd: install, update_cmd: update }) => ({ type: "agent.rule.set", harness, row, ...given({ min_version, install, update }), ...(now?.status.length > 0 && { status: now.status }) }),
  });

/** Whose a rule is. @param {AgentRuleRow["by"]} by */
const whose = (by) => (by.kind === "plugin" ? `From ${by.plugin}` : by.kind.startsWith("user") ? "Yours" : `From ${by.kind === "agent" ? "an agent" : "a script"}`);

/** @param {Settings} v @param {AgentRuleRow} rule @param {number} i */
function ruleRow(v, rule, i) {
  const id = `overlay-${i}`;
  const { min_version, runs_install = rule.install, runs_update = rule.update, pending, status, why } = rule;
  const send = (/** @type {"approve" | "reject" | "remove"} */ what) => (/** @type {Context} */ cx) => v.do(cx, { type: `agent.rule.${what}`, rule: rule.rule });
  return row(
    id,
    facts(harnessName(pageId(rule.harness)), rule.row),
    facts(min_version && `At least ${min_version}`, runs_install && `Install: ${runs_install}`, runs_update && `Update: ${runs_update}`, ...status.map(({ pattern, means }) => `“${pattern}” means ${means}`), why, whose(rule.by)),
    beside(
      pill(pending ? ["warning", "Waiting for you"] : ["success", "Active"]),
      pending && [act(v, "agent.rule.approve", `${id}-approve`, "Approve", send("approve")), act(v, "agent.rule.reject", `${id}-reject`, "Reject", send("reject"), quiet)],
      act(v, "agent.rule.set", `${id}-template`, "Use as template…", (cx) => askRule(v, cx, rule), quiet),
      act(v, "agent.rule.remove", `${id}-remove`, "Remove", send("remove"), quiet),
    ),
  );
}

/** @param {Settings} v */
function rules(v) {
  const all = v.rules?.rules;
  return group(
    "Setup rules",
    "Mods and agents can propose how an agent is installed or updated: an overlay. None is used before you approve it.",
    all?.map((rule, i) => ruleRow(v, rule, i)),
    spot("overlays", row("overlay-new", !all ? (v.rules?.error ?? UNREAD) : all.length > 0 ? "Another overlay" : "No overlays yet", "", act(v, "agent.rule.set", "overlay-add", "New overlay…", (cx) => askRule(v, cx)))),
  );
}

const RULES = "rules";

/** Every agent beside each other, each with how it is; a click shows its settings. @param {Settings} v @param {string} tab */
const agents = (v, tab) =>
  columns(
    140,
    Object.entries(HARNESSES).map(([id, { name, icon }]) => {
      const state = stateOf(v, shownOf(v, id));
      return option(
        `${name}, ${state[1]}`,
        id === tab,
        (cx) => v.turn(cx, { harness: id }),
        Stack.new()
          .flex_1()
          .min_w_0()
          .spacing("sm")
          .child(Row.new().spacing("sm").child(Icon.new(icon).ink(id === tab ? "accent" : "secondary")).child(Text.new(name).weight("medium").flex_1().min_w_0()))
          .child(Row.new().child(pill(state))),
      );
    }),
  );

/** The way to the rules. It is over the agent's settings while one waits for an answer, and under them otherwise. @param {Settings} v @param {number} waits */
const toRules = (v, waits) =>
  group(
    "",
    "",
    row(
      "harness-rules-row",
      waits > 0 ? `${plural(waits, "setup rule")} ${waits === 1 ? "waits" : "wait"} for you` : "Setup rules",
      "What mods and agents propose for how these are installed and updated.",
      button("harness-rules", waits > 0 ? "Review" : "Show", (cx) => v.turn(cx, { harness: RULES }), { variant: waits > 0 ? "primary" : "ghost" }),
    ),
  );

/** @param {Settings} v */
export function harnesses(v) {
  const known = Object.keys(HARNESSES);
  const tab = [v.harness, pageId(v.views.start?.last)].find((id) => id === RULES || known.includes(id)) ?? known[0];
  const waits = v.waiting("harnesses");
  const agent = () => {
    const h = shownOf(v, tab);
    return [setUp(v, h), HARNESSES[tab].accounts && accounts(v, h), starts(v, h), projects(v, h)];
  };
  return [
    lead(agents(v, tab)),
    tab !== RULES && waits > 0 && toRules(v, waits),
    v.views.settings?.choices_problem &&
      group(
        "The projects' choices cannot be read",
        facts(v.views.settings.choices_problem, "Projects follow the choices for every project"),
        row("project-harnesses", "Start over", "Every project then follows the defaults. You can undo it.", act(v, "agent.configure_reset", "project-harnesses-reset", "Reset them", (cx) => v.do(cx, { type: "agent.configure_reset" }))),
      ),
    tab === RULES ? rules(v) : agent(),
    tab !== RULES && waits === 0 && toRules(v, waits),
  ];
}
