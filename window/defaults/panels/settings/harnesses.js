// Harnesses: which coding agents are here, each on a tab of its own: how it is installed and starts, its
// accounts, and what a project chose otherwise. And the rules mods propose for their setup.

import { Icon, IconButton, Row, Stack, Text } from "deckhand-ui";
import { toast } from "deckhand";
import { HARNESSES, INSTALL, SOURCE, effortOf, facts, globalChoice, harnessName, harnessState, nameOf, plural, titled } from "./model.js";
import { beside, button, columns, dim, group, hero, lead, line, note, option, pill, row, said, spot, wide } from "./parts.js";
import { setting } from "./switches.js";

const SKIPS = { claude: "claude_skip_permissions", codex: "codex_full_access" };
const METHODS = [["oauth-personal", "Google account"], ["oauth-business", "Google Workspace"], ["gemini-api-key", "Gemini API key"], ["agent-platform", "Agent platform"]];
const quiet = /** @type {const} */ ({ variant: "ghost" });

const accountsOf = (v, harness) => v.s[`${harness}_accounts`] ?? [];

// ---- what is sent for an account: Claude Code and Codex share their commands, Antigravity has its own ----

/** @returns {import("deckhand").Command} */
export const useAccount = (harness, account) => (harness === "agy" ? { type: "set_antigravity_account_default", account } : { type: "set_claude_account_default", harness, account });
/** @returns {import("deckhand").Command} */
export const removeAccount = (harness, account) => (harness === "agy" ? { type: "remove_antigravity_account", account } : { type: "remove_claude_account", harness, account });
/** @returns {import("deckhand").Command} */
export const renameAccount = (harness, account, label) => (harness === "agy" ? { type: "rename_antigravity_account", account, label } : { type: "rename_claude_account", harness, account, label });

function askAccount(v, cx, harness) {
  if (harness !== "agy") {
    return v.ask(cx, {
      title: `Add a ${harnessName(harness)} account`,
      description: "An account is a config folder of its own. Deckhand keeps the folder and the name, never a password.",
      submit: "Add account",
      fields: [
        { key: "dir", label: "Folder", hint: `One that is there, such as /Users/you/.${harness}-work.`, folder: true },
        { key: "label", label: "Name", hint: "Leave it empty to take the folder's.", optional: true },
      ],
      check: ({ dir }) => (dir.startsWith("/") ? "" : "Give the whole path, from /."),
      run: ({ dir, label }) => ({ type: "add_claude_account", harness, dir, ...(label && { label }) }),
    });
  }
  v.ask(cx, {
    title: "Add an Antigravity account",
    description: "Choose a folder or name a new profile. For Google, run /antigravity login <name> in a pi tab after adding the account.",
    submit: "Add account",
    fields: [
      { key: "dir", label: "Profile folder", hint: "Leave blank to create a new profile.", optional: true, folder: true },
      { key: "method", label: "Sign in with", kind: "choice", value: METHODS[0][0], options: METHODS },
      { key: "name", label: "New profile", hint: "Lower-case letters, digits and -.", optional: true },
      { key: "label", label: "Name", hint: "As it is shown in lists.", optional: true },
      { key: "gcp_project", label: "Google Cloud project", hint: "For Google Workspace.", optional: true },
      { key: "gcp_location", label: "Google Cloud location", hint: "For Google Workspace.", optional: true },
    ],
    check: ({ dir, name, method, gcp_project, gcp_location }) => {
      if (Boolean(dir) === Boolean(name)) return "Choose a folder or name a new profile, not both.";
      if (method !== "oauth-business") return "";
      if (!gcp_project && !gcp_location) return "Enter the Google Cloud project and location.";
      if (!gcp_project) return "Enter the Google Cloud project.";
      return gcp_location ? "" : "Enter the Google Cloud location.";
    },
    run: (values) => ({ type: "add_antigravity_account", ...Object.fromEntries(Object.entries(values).filter(([, value]) => value)) }),
  });
}

/**
 * Starts a session with an account in the project on screen, or in one that is asked for. The types are of the
 * last released commands: `new_claude_session` has had its `harness` since.
 */
function startWith(v, cx, harness, account, said = "") {
  /** @returns {import("deckhand").Command} */
  const start = (project_id) => /** @type {any} */ ({ type: "new_claude_session", project_id, account: account.id, ...(harness !== "claude" && { harness }) });
  const started = () => {
    v.leave();
    if (said) toast(said);
  };
  const here = v.projectOf(v.planTarget.id);
  if (here) return v.do(cx, start(here.id), started);
  const projects = v.localProjects();
  if (projects.length === 0) return toast("Add a project first: a session works in one", "warning");
  v.ask(cx, {
    title: `Start ${harnessName(harness)} with ${account.name || "this account"}`,
    submit: "Start session",
    fields: [{ key: "project", label: "Project", kind: "choice", value: String(projects[0].id), options: projects.map((project) => [String(project.id), nameOf(project)]) }],
    run: ({ project }) => start(Number(project)),
    then: started,
  });
}

/** Where an account's folder is: the core's own state says it, the settings do not. */
function folderOf(v, harness, account) {
  const all = v.core?.[harness === "agy" ? "antigravity_accounts" : `${harness}_accounts`] ?? [];
  return all.find((one) => (harness === "agy" && one.name === account.id) || one.label === account.id || one.dir === account.id)?.dir ?? "";
}

/** The projects that have an account: by their own choice, or because it was used there last. */
const usersOf = (h, account, source) => (h.projects ?? []).filter((project) => project.account_source === source && (project.account === account.name || project.account === account.id));

/** @returns {import("deckhand").Command} */
const choose = (project_id, harness, field, value = "") => ({ type: "set_project_harness", project_id, harness, field, value });

function accountRow(v, h, account, i) {
  const harness = h.id;
  const id = `${harness}-account-${i}`;
  const name = account.name || "Default";
  const open = v.unfolded === id;
  const [own, last] = [usersOf(h, account, "project"), usersOf(h, account, "last_used")];
  const folder = folderOf(v, harness, account);
  const out = account.sign_in === "signed_out";
  const remove = (cx) =>
    v.confirm(cx, { title: `Remove ${name}?`, message: `${harnessName(harness)} no longer starts with this account here. Its folder stays where it is.`, label: "Remove", command: removeAccount(harness, account.id) });
  const rename = (cx) =>
    v.ask(cx, {
      title: `Rename ${name}`,
      submit: "Rename",
      fields: [{ key: "label", label: "Name", hint: "Leave it empty to go back to its folder's name.", value: account.name, optional: true }],
      run: ({ label }) => renameAccount(harness, account.id, label),
    });
  const login = `/antigravity login ${account.id}`;
  return [
    row(
      id,
      name,
      facts(
        account.method,
        account.models > 0 && plural(account.models, "model"),
        account.missing && "Its folder is gone",
        account.can_remove === false && "Your shell's account, which stays",
        own.length > 0 && `${plural(own.length, "project")} ${own.length === 1 ? "has" : "have"} it chosen`,
      ),
      beside(
        account.missing ? pill(["danger", "Unavailable"]) : account.sign_in && pill(out ? ["warning", "Signed out"] : ["neutral", titled(account.sign_in)]),
        account.is_default ? pill(["success", "In use"]) : button(`${id}-use`, "Use", (cx) => v.do(cx, useAccount(harness, account.id)), { disabled: account.missing === true }),
        button(`${id}-more`, open ? "Less" : "More", (cx) => v.unfold(id, cx), quiet),
      ),
    ),
    open &&
      wide(
        folder && Text.new(folder).size("sm").ink("muted").mono().truncate(),
        last.length > 0 && note(`Used last in ${last.map((project) => project.name).join(", ")}.`),
        line(
          harness !== "agy" && button(`${id}-sign-in`, "Sign in…", (cx) => startWith(v, cx, harness, account, INSTALL[harness][1]), { disabled: account.missing === true }),
          button(`${id}-start`, "Start tab with this account", (cx) => startWith(v, cx, harness, account), { disabled: account.missing === true }),
          harness === "agy" &&
            button(`${id}-login`, `Copy ${login}`, (cx) => {
              cx.write_to_clipboard(login);
              toast("Copied: paste it in a pi tab to sign in");
            }),
          folder && !account.missing && button(`${id}-reveal`, "Reveal in Finder", (cx) => v.do(cx, { type: "reveal_in_finder", path: folder }), quiet),
          button(`${id}-rename`, "Rename…", rename, quiet),
          account.can_remove && button(`${id}-remove`, "Remove…", remove, { ...quiet, disabled: own.length > 0 }),
        ),
        account.can_remove && own.length > 0 && note("These projects have it chosen. Give them the default first, then it can be removed.", "warning"),
        own.map((project) =>
          line(Text.new(project.name).flex_1().min_w_0().truncate(), button(`${id}-free-${project.project_id}`, "Use default", (cx) => v.do(cx, choose(project.project_id, harness, "account")), quiet)),
        ),
        own.length > 1 && line(button(`${id}-free-all`, "Use default in all of them", (cx) => v.do(cx, own.map((project) => choose(project.project_id, harness, "account"))))),
      ),
  ];
}

const accounts = (v, h) =>
  group(
    "Accounts",
    "New sessions start with the one in use, unless their project chose another.",
    accountsOf(v, h.id).map((account, i) => accountRow(v, h, account, i)),
    spot(`${h.id}_accounts`, row(`${h.id}-account-new`, "Another account", "Deckhand keeps its folder and its name, never a password.", button(`${h.id}-account-add`, "Add account…", (cx) => askAccount(v, cx, h.id)))),
  );

// ---- how a harness starts ----

/** The fields for a model and how much it thinks, as they are now. pi says which models there are; another agent takes the name it is given. */
function modelFields(v, harness, model, thinking, inherit) {
  const { levels } = HARNESSES[harness];
  const listed = (options, value) => (value === "" || options.some(([own]) => own === value) ? options : [...options, [value, value]]);
  const models = harness === "pi" ? (v.s.choices?.models ?? []).map(({ id }) => [id, id]) : [];
  return [
    models.length > 0
      ? { key: "model", label: "Model", kind: /** @type {const} */ ("choice"), value: model, options: listed([["", inherit.model], ...models], model), optional: true }
      : { key: "model", label: "Model", hint: `As ${harnessName(harness)} itself names it. Empty: ${inherit.model}.`, value: model, optional: true },
    { key: "thinking", label: effortOf(harness), kind: /** @type {const} */ ("choice"), value: thinking, options: listed([["", inherit.thinking], ...levels.map((level) => [level, titled(level)])], thinking), optional: true },
  ];
}

/** The model and the thinking for every project. The command takes both, so the one that is not changed is sent as it was. */
function askModel(v, cx, h) {
  const [model, thinking] = [globalChoice(h, "model"), globalChoice(h, "thinking")];
  const unknown = model === null || thinking === null;
  v.ask(cx, {
    title: `${harnessName(h.id)}'s default model`,
    description: unknown ? "Every project has its own choice, so what is saved for the others cannot be shown. Both are replaced by what is here." : "For every project that has no choice of its own.",
    submit: "Save",
    fields: modelFields(v, h.id, model ?? "", thinking ?? "", { model: "Its own default", thinking: "Its own default" }),
    run: ({ model, thinking }) => ({ type: "set_harness_model", harness: h.id, model, thinking }),
  });
}

const askFlags = (v, cx, harness) =>
  v.ask(cx, {
    title: `${harnessName(harness)}'s launch options`,
    description: "They go before a tab's own options and replace the ones saved here. What is saved is not shown, because it may hold a secret.",
    submit: "Save",
    fields: [{ key: "flags", label: "Options", hint: "One line, as in a shell. Empty is none.", optional: true }],
    run: ({ flags }) => ({ type: "set_harness_flags", harness, flags }),
  });

// ---- what a project chose ----

/** What can be chosen for a project: the field, its name, and what it is when nothing says. */
const fieldsOf = (harness) => [...(HARNESSES[harness].accounts ? [["account", "Account", "Your shell's account"]] : []), ["model", "Model", "Its own default"], ["thinking", effortOf(harness), "Its own default"], ["flags", "Launch options", "None"]];

const isOwn = (project, field) => project[`${field}_source`] === "project";
const hasOwn = (harness, project) => fieldsOf(harness).some(([field]) => isOwn(project, field));

/** What a field is in a project now. Options that another machine may not see are only counted. */
const valueOf = (project, field, none) => (field === "flags" ? project.flags || (project.flag_count > 0 ? plural(project.flag_count, "option") : none) : field === "thinking" ? titled(project[field] ?? "") || none : project[field] || none);

/** Asks for a project's own choices, each as it is now; empty follows the default. Only what was changed is sent. */
function askProject(v, cx, h, project) {
  const harness = h.id;
  const own = (field) => (isOwn(project, field) ? (project[field] ?? "") : "");
  const follow = (field, none) => {
    const now = isOwn(project, field) ? (field === "account" ? h.chosen : globalChoice(h, field)) : project[field];
    return `Use default (${(field === "thinking" ? titled(now ?? "") : now) || none})`;
  };
  const all = accountsOf(v, harness);
  const saved = all.find((one) => one.name === own("account") || one.id === own("account"));
  const account = saved?.id ?? own("account");
  const before = { account, model: own("model"), thinking: own("thinking"), flags: own("flags") };
  const gone = account !== "" && !saved;
  v.ask(cx, {
    title: `${harnessName(harness)} in ${project.name}`,
    description: "New tabs use these choices instead of the global defaults. Leave a field empty to inherit its default.",
    submit: "Save",
    fields: [
      ...(HARNESSES[harness].accounts
        ? [{ key: "account", label: "Account", kind: /** @type {const} */ ("choice"), value: account, options: [["", follow("account", "your shell's")], ...all.map((one) => [one.id, one.missing ? `${one.name} (unavailable)` : one.name || "Default"]), ...(gone ? [[account, `${account} (unavailable)`]] : [])], optional: true }]
        : []),
      ...modelFields(v, harness, before.model, before.thinking, { model: follow("model", "its own"), thinking: follow("thinking", "its own") }),
      { key: "flags", label: "Launch options", hint: "One line, as in a shell. Empty follows the default.", value: before.flags, optional: true },
    ],
    warn: ({ account }) => account === before.account && (gone || saved?.missing) ? "The saved account is unavailable. Choose another account or use the default." : "",
    check: ({ account }) => (account && account !== before.account && all.find(({ id }) => id === account)?.missing ? "That account's folder is gone: choose another." : ""),
    run: (values) =>
      fieldsOf(harness)
        .map(([field]) => field)
        .filter((field) => values[field] !== before[field])
        .map((field) => choose(project.project_id, harness, field, values[field])),
  });
}

/** What a harness starts with in a project, why, and the way back to the default, all of it or one field. */
export function projectChoices(v, h, project, id, label) {
  const undo = v.s.undo ?? {};
  return [
    row(
      id,
      label,
      hasOwn(h.id, project) ? "Has choices of its own." : "Follows the defaults.",
      beside(
        v.undoable && undo.area === "harnesses" && undo.project_id === project.project_id && button(`${id}-undo`, "Undo", (cx) => v.undo(cx), { ...quiet, disabled: v.sending > 0 }),
        hasOwn(h.id, project) && button(`${id}-reset`, "Reset", (cx) => v.do(cx, { type: "set_project_harness", project_id: project.project_id, harness: h.id, field: "all" }), quiet),
        button(`${id}-set`, "Change…", (cx) => askProject(v, cx, h, project)),
      ),
    ),
    wide(
      fieldsOf(h.id).map(([field, name, none]) =>
        line(
          dim(name).w(104).flex_none(),
          Text.new(valueOf(project, field, none)).size("sm").wrap().flex_1().flex_basis(104).min_w_0(),
          pill([isOwn(project, field) ? "info" : "neutral", SOURCE[project[`${field}_source`]] ?? "Not set"]),
          isOwn(project, field) && button(`${id}-${field}-default`, "Use default", (cx) => v.do(cx, choose(project.project_id, h.id, field)), quiet),
        ),
      ),
    ),
  ];
}

/** What a project chose itself, in one line. */
const ownOf = (harness, project) => facts(...fieldsOf(harness).filter(([field]) => isOwn(project, field)).map(([field, name, none]) => `${name}: ${valueOf(project, field, none)}`));

/** The projects a harness starts otherwise in. Each is changed in its own settings; one that has none there is only given back the default. */
function projects(v, h) {
  const own = (h.projects ?? []).filter((project) => hasOwn(h.id, project));
  const first = v.projectOf(v.current.id) ?? v.localProjects()[0];
  return group(
    "Projects that differ",
    "Every other project follows the defaults above.",
    own.map((project) => {
      const id = `${h.id}-project-${project.project_id}`;
      const there = v.projectOf(project.project_id);
      return row(
        id,
        project.name,
        ownOf(h.id, project),
        there
          ? button(`${id}-open`, "Open", (cx) => v.pickProject(project.project_id, cx), { tip: `Settings of ${project.name}` })
          : button(`${id}-reset`, "Reset", (cx) => v.do(cx, { type: "set_project_harness", project_id: project.project_id, harness: h.id, field: "all" }), quiet),
      );
    }),
    spot(`${h.id}-projects`, row(`${h.id}-projects-all`, own.length > 0 ? "Another project" : "None yet", "", beside(first && button(`${h.id}-projects-open`, "Project settings…", (cx) => v.pickProject(first.id, cx), quiet)))),
  );
}

function starts(v, h) {
  const harness = h.id;
  const [model, thinking] = [globalChoice(h, "model"), globalChoice(h, "thinking")];
  const now = model === null || thinking === null ? "Every project has its own choice." : facts(model || "Its own default model", thinking ? `${effortOf(harness)}: ${titled(thinking)}` : "");
  return group(
    "Defaults",
    "For new tabs of every project. The ones that run keep what they started with.",
    row(`${harness}-model`, `Model and ${effortOf(harness).toLowerCase()}`, now, button(`${harness}-model-set`, "Change…", (cx) => askModel(v, cx, h))),
    spot(`${harness}_default_flags`, row(`${harness}-flags`, "Launch options", h.flag_count ? `${plural(h.flag_count, "option")} saved` : "None", button(`${harness}-flags-set`, "Set…", (cx) => askFlags(v, cx, harness)))),
    SKIPS[harness] && setting(v, SKIPS[harness]),
    harness === "claude" && [setting(v, "claude_usage_statusline"), setting(v, "claude_usage_background")],
  );
}

// ---- installing ----

/** What there is to do before a harness can be used, a step to a row. */
export function steps(harness, h) {
  const [command, after] = INSTALL[harness] ?? ["", ""];
  const here = h.installed === true;
  return [
    { id: "install", done: here, text: here ? facts("Installed", h.version) : "Install it", command: here ? "" : command },
    { id: "version", done: here && !h.update_available, text: h.update_available ? facts("Update it: this version is too old for Deckhand", h.update_note) : "A version Deckhand works with", command: h.update_available ? (h.update_command ?? (h.update_note ? "" : command)) : "" },
    { id: "sign-in", done: here && !h.signed_out, text: here && !h.signed_out ? "Nothing says it is signed out" : after, command: "" },
  ];
}

function setUp(v, h) {
  const harness = h.id;
  const missing = !h.pending && h.installed !== true;
  return group(
    "",
    "",
    hero(
      `${harness}_status`,
      { icon: HARNESSES[harness].icon, title: harnessName(harness), about: facts(h.version && `Version ${h.version}`, h.plan, h.chosen && `Account: ${h.chosen}`) },
      IconButton.new(`${harness}-again`, "refresh-cw", "Check again").on_click((_, cx) => void v.do(cx, { type: "rescan" }, () => void v.point("settings"))),
      harness === "agy" && missing && button("agy-install-go", "Install agy…", (cx) => v.do(cx, { type: "install_agy" }), { variant: "primary", tip: "Downloaded from Google, checked, and put in your home folder. You are asked first." }),
      harness === "pi" && button("pi-restart-go", "Restart tabs", (cx) => v.do(cx, { type: "pi_restart_updated" }), { tip: "After an update: restarts the tabs that run an older pi" }),
      // Codex has no such restart (`update_bar` in `src/core/harness_adapters.odin`): the core refuses it
      harness === "claude" && button("claude-restart-go", "Restart tabs", (cx) => v.do(cx, { type: "claude_restart_changed", harness, update: true }), { tip: "After an update: restarts the tabs that run an older one" }),
    ),
    h.pending || (h.installed && !h.signed_out && !h.update_available)
      ? []
      : steps(harness, h).filter(({ done }) => !done).map(({ id, text, command }) =>
          row(
            `${harness}-step-${id}`,
            text,
            command,
            beside(command && button(`${harness}-step-${id}-copy`, "Copy command", (cx) => cx.write_to_clipboard(command)), pill(["warning", "To do"])),
          ),
        ),
  );
}

// ---- rules of mods ----

/** The agents whose setup takes rules (`apply_harness_overlay_set` in `src/core/harness_overlay.odin`). */
const RULED = ["claude", "pi", "codex"];

/** A rule is never changed: another is made, from the words of one there is when `now` is given. */
const askOverlay = (v, cx, now) =>
  v.ask(cx, {
    title: now ? `New overlay from ${facts(harnessName(now.harness), now.row_id)}` : "New overlay",
    description: `Changes how Deckhand installs, updates or checks one row of an agent's setup. A minimum version can only go up.${now ? " The one it starts from stays as it is." : ""}`,
    submit: "Save as new overlay",
    fields: [
      { key: "harness", label: "Agent", kind: "choice", value: now?.harness ?? "pi", options: RULED.map((id) => [id, harnessName(id)]) },
      { key: "row_id", label: "Row", hint: "Its id in the setup, such as claude or pi-subagents.", value: now?.row_id ?? "" },
      { key: "min_version", label: "At least version", value: now?.content?.min_version ?? "", optional: true },
      { key: "install_cmd", label: "Install command", value: now?.content?.install_cmd ?? "", optional: true },
      { key: "update_cmd", label: "Update command", value: now?.content?.update_cmd ?? "", optional: true },
    ],
    check: ({ min_version, install_cmd, update_cmd }) => (min_version || install_cmd || update_cmd ? "" : "Give a version or a command."),
    run: (values) => ({ type: "harness_overlay_set", ...Object.fromEntries(Object.entries(values).filter(([, value]) => value)) }),
  });

function overlayRow(v, overlay, i) {
  const id = `overlay-${i}`;
  const { min_version, install_cmd, update_cmd } = overlay.content ?? {};
  const answer = (reject) => (cx) => v.do(cx, { type: "harness_overlay_approve", overlay_id: overlay.id, ...(reject && { reject }) });
  const waits = overlay.status === "pending";
  return row(
    id,
    facts(harnessName(overlay.harness), overlay.row_id),
    facts(min_version && `At least ${min_version}`, install_cmd && `Install: ${install_cmd}`, update_cmd && `Update: ${update_cmd}`, overlay.scope && `From ${overlay.scope}`),
    beside(
      pill(waits ? ["warning", "Waiting for you"] : overlay.status === "active" ? ["success", "Active"] : ["neutral", titled(overlay.status)]),
      waits && [button(`${id}-approve`, "Approve", answer(false)), button(`${id}-reject`, "Reject", answer(true), { variant: "ghost" })],
      button(`${id}-template`, "Use as template…", (cx) => askOverlay(v, cx, overlay), { variant: "ghost" }),
      button(`${id}-remove`, "Remove", (cx) => v.do(cx, { type: "harness_overlay_remove", overlay_id: overlay.id }), { variant: "ghost" }),
    ),
  );
}

function rules(v) {
  const overlays = v.s.harness_overlays ?? [];
  return group(
    "Setup rules",
    "Mods and agents can propose how an agent is installed or updated: an overlay. None is used before you approve it.",
    overlays.map((overlay, i) => overlayRow(v, overlay, i)),
    spot("overlays", row("overlay-new", overlays.length > 0 ? "Another overlay" : "No overlays yet", "", button("overlay-add", "New overlay…", (cx) => askOverlay(v, cx)))),
  );
}

const RULES = "rules";

/** Every agent beside each other, each with how it is; a click shows its settings. */
function agents(v, tab) {
  const all = v.s.harnesses ?? [];
  return columns(
    140,
    Object.entries(HARNESSES).map(([id, { name, icon }]) => {
      const h = all.find((one) => one.id === id);
      const state = harnessState(h ?? { pending: true });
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
}

/** The way to the rules. It is over the agent's settings while one waits for an answer, and under them otherwise. */
function toRules(v, waits) {
  return group(
    "",
    "",
    row(
      "harness-rules-row",
      waits > 0 ? `${plural(waits, "setup rule")} ${waits === 1 ? "waits" : "wait"} for you` : "Setup rules",
      "What mods and agents propose for how these are installed and updated.",
      button("harness-rules", waits > 0 ? "Review" : "Show", (cx) => v.turn(cx, { harness: RULES }), { variant: waits > 0 ? "primary" : "ghost" }),
    ),
  );
}

export function harnesses(v) {
  const { s } = v;
  const known = Object.keys(HARNESSES);
  const tab = v.harness === RULES ? RULES : known.includes(v.harness) ? v.harness : known.includes(s.last_harness) ? s.last_harness : known[0];
  const h = (s.harnesses ?? []).find(({ id }) => id === tab);
  const waits = (s.harness_overlays ?? []).filter(({ status }) => status === "pending").length;
  return [
    lead(agents(v, tab)),
    tab !== RULES && waits > 0 && toRules(v, waits),
    s.project_harnesses_invalid &&
      group("The projects' choices cannot be read", "Their file is damaged, so projects follow the choices for every project.", row("project-harnesses", "Start over", "Every project then follows the defaults. You can undo it.", button("project-harnesses-reset", "Reset them", (cx) => v.do(cx, { type: "reset_project_harnesses" })))),
    tab === RULES ? rules(v) : h ? [setUp(v, h), HARNESSES[tab].accounts && accounts(v, h), starts(v, h), projects(v, h)] : group(harnessName(tab), "", said("Looking for installed agents…")),
    tab !== RULES && waits === 0 && toRules(v, waits),
  ];
}
