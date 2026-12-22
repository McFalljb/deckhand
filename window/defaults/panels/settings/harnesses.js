// Harnesses & Agent Setup: which coding agents are here, how each is installed and starts, their accounts,
// the instructions they read, and the rules mods propose for them.

import { Icon, InlineEditRow, Select, Text } from "deckhand-ui";
import { run, toast } from "deckhand";
import { HARNESSES, INSTALL, facts, harnessName, harnessState, plural, titled } from "./model.js";
import { beside, button, group, line, note, pill, row, said, wide } from "./parts.js";
import { setting } from "./switches.js";

const SKIPS = { claude: "claude_skip_permissions", codex: "codex_full_access" };
const METHODS = [["oauth-personal", "Google account"], ["oauth-business", "Google Workspace"], ["gemini-api-key", "Gemini API key"], ["agent-platform", "Agent platform"]];
/** The files the agents are set up with, and the action that opens each. @type {[string, string, import("deckhand").ActionId][]} */
const FILES = [
  ["pi", "settings.json", "edit_pi_settings"],
  ["pi", "models.json", "edit_pi_models"],
  ["pi", "AGENTS.md", "edit_pi_agents_md"],
  ["pi", "The project's settings.json", "edit_project_settings"],
  ["claude", "settings.json", "edit_claude_settings"],
  ["claude", "CLAUDE.md", "edit_claude_md"],
  ["claude", "The project's settings.json", "edit_claude_project_settings"],
];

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
        { key: "dir", label: "Folder", hint: `The whole path of one that is there, such as /Users/you/.${harness}-work.` },
        { key: "label", label: "Name", hint: "Leave it empty to take the folder's.", optional: true },
      ],
      check: ({ dir }) => (dir.startsWith("/") ? "" : "Give the whole path, from /."),
      run: ({ dir, label }) => ({ type: "add_claude_account", harness, dir, ...(label && { label }) }),
    });
  }
  v.ask(cx, {
    title: "Add an Antigravity account",
    description: "Use a profile folder you have, or name a new one. You sign in from a pi tab, with /antigravity login.",
    submit: "Add account",
    fields: [
      { key: "dir", label: "Profile folder", hint: "One that is there. Leave it empty to make a new profile.", optional: true },
      { key: "name", label: "New profile", hint: "Lower-case letters, digits and -.", optional: true },
      { key: "label", label: "Name", hint: "As it is shown in lists.", optional: true },
      { key: "method", label: "Sign in with", kind: "choice", value: METHODS[0][0], options: METHODS },
      { key: "gcp_project", label: "Google Cloud project", hint: "For Google Workspace.", optional: true },
      { key: "gcp_location", label: "Google Cloud location", hint: "For Google Workspace.", optional: true },
    ],
    check: ({ dir, name, method, gcp_project, gcp_location }) =>
      Boolean(dir) === Boolean(name) ? "Give a folder or a new profile, one of the two." : method === "oauth-business" && !(gcp_project && gcp_location) ? "Google Workspace needs a project and a location." : "",
    run: (values) => ({ type: "add_antigravity_account", ...Object.fromEntries(Object.entries(values).filter(([, value]) => value)) }),
  });
}

function accountRow(v, harness, account, i) {
  const id = `${harness}-account-${i}`;
  const name = account.name || "Default";
  const remove = (cx) =>
    v.confirm(cx, { title: `Remove ${name}?`, message: `${harnessName(harness)} no longer starts with this account here. Its folder stays where it is.`, label: "Remove", command: removeAccount(harness, account.id) });
  const rename = (cx) =>
    v.ask(cx, {
      title: `Rename ${name}`,
      submit: "Rename",
      fields: [{ key: "label", label: "Name", value: account.name }],
      run: ({ label }) => renameAccount(harness, account.id, label),
    });
  return row(
    id,
    name,
    facts(account.method, account.sign_in && titled(account.sign_in), account.models > 0 && plural(account.models, "model"), account.missing && "Its folder is gone"),
    beside(
      account.is_default ? pill(["success", "In use"]) : button(`${id}-use`, "Use", (cx) => v.do(cx, useAccount(harness, account.id))),
      button(`${id}-rename`, "Rename…", rename, { variant: "ghost" }),
      account.can_remove && button(`${id}-remove`, "Remove…", remove, { variant: "ghost" }),
    ),
  );
}

const accounts = (v, harness) =>
  group(
    `${harnessName(harness)} accounts`,
    "New sessions start with the one in use, unless their project chose another.",
    accountsOf(v, harness).map((account, i) => accountRow(v, harness, account, i)),
    row(`${harness}-account-new`, "Another account", "", button(`${harness}-account-add`, "Add account…", (cx) => askAccount(v, cx, harness))),
  );

// ---- how a harness starts ----

function askModel(v, cx, harness) {
  const { levels, name } = HARNESSES[harness];
  v.ask(cx, {
    title: `${name}'s model`,
    description: "Both are replaced together. Empty is the agent's own default.",
    submit: "Save",
    fields: [
      { key: "model", label: "Model", hint: "As the agent itself names it.", optional: true },
      { key: "thinking", label: "Thinking", kind: "choice", options: [["", "Its own default"], ...levels.map((level) => [level, titled(level)])], optional: true },
    ],
    run: ({ model, thinking }) => ({ type: "set_harness_model", harness, model, thinking }),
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

function askProject(v, cx, harness, own) {
  const fields = [["model", "Model"], ["thinking", "Thinking"], ["flags", "Launch options"], ...(HARNESSES[harness].accounts ? [["account", "Account"]] : [])];
  v.ask(cx, {
    title: `${harnessName(harness)} in a project`,
    description: "What a project sets goes before the choices for every project.",
    submit: "Save",
    fields: [
      { key: "project", label: "Project", kind: "choice", value: String(own ?? v.localProjects()[0]?.id ?? ""), options: v.localProjects().map((project) => [String(project.id), project.label || project.name]) },
      { key: "field", label: "Setting", kind: "choice", value: "model", options: fields },
      { key: "value", label: "Value", hint: "Leave it empty to follow the choice for every project.", optional: true },
    ],
    run: ({ project, field, value }) => ({ type: "set_project_harness", project_id: Number(project), harness, field, value }),
  });
}

const setHere = (project) => [["account", project.account_source], ["model", project.model_source], ["thinking", project.thinking_source], ["options", project.flags_source]].filter(([, source]) => source === "project").map(([name]) => name);

function starts(v, harness, h) {
  const { name } = HARNESSES[harness];
  const own = (h.projects ?? []).filter((project) => setHere(project).length > 0);
  return group(
    `How ${name} starts`,
    "For new tabs. The ones that run keep what they started with.",
    row(`${harness}-model`, "Model and thinking", "For every project.", button(`${harness}-model-set`, "Choose…", (cx) => askModel(v, cx, harness))),
    row(`${harness}-flags`, "Launch options", h.flag_count ? `${plural(h.flag_count, "option")} saved` : "None", button(`${harness}-flags-set`, "Set…", (cx) => askFlags(v, cx, harness))),
    SKIPS[harness] && setting(v, SKIPS[harness]),
    harness === "claude" && [setting(v, "claude_usage_statusline"), setting(v, "claude_usage_background")],
    harness === "pi" && wide(InlineEditRow.new(v.edits.pi_path).on_save((path, cx) => v.do(cx, { type: "set_pi_path", path: path.trim() })), note("The pi that runs jobs. Empty is the one your shell finds.")),
    own.map((project) =>
      row(
        `${harness}-project-${project.project_id}`,
        project.name,
        `Its own ${setHere(project).join(", ")}`,
        beside(
          button(`${harness}-project-${project.project_id}-set`, "Change…", (cx) => askProject(v, cx, harness, project.project_id), { variant: "ghost" }),
          button(`${harness}-project-${project.project_id}-reset`, "Reset", (cx) => v.do(cx, { type: "set_project_harness", project_id: project.project_id, harness, field: "all" }), { variant: "ghost" }),
        ),
      ),
    ),
    v.localProjects().length > 0 && row(`${harness}-project-new`, "In one project", "Another account, model or options there.", button(`${harness}-project-add`, "Set for a project…", (cx) => askProject(v, cx, harness))),
  );
}

// ---- installing ----

/** What there is to do before a harness can be used, a step to a row. */
export function steps(harness, h) {
  const [command, after] = INSTALL[harness] ?? ["", ""];
  const here = h.installed === true;
  return [
    { id: "install", done: here, text: here ? facts("Installed", h.version) : "Install it", command: here ? "" : command },
    { id: "version", done: here && !h.update_available, text: h.update_available ? "Update it: this version is too old for Deckhand" : "A version Deckhand works with", command: h.update_available ? command : "" },
    { id: "sign-in", done: here && !h.signed_out, text: here && !h.signed_out ? "Nothing says it is signed out" : after, command: "" },
  ];
}

function setUp(v, harness, h) {
  const missing = !h.pending && h.installed !== true;
  return group(
    `Set up ${harnessName(harness)}`,
    h.pending ? "Still looking for it." : "",
    h.pending
      ? []
      : steps(harness, h).map(({ id, done, text, command }) =>
          row(
            `${harness}-step-${id}`,
            text,
            command,
            beside(command && button(`${harness}-step-${id}-copy`, "Copy command", (cx) => cx.write_to_clipboard(command)), pill(done ? ["success", "Done"] : ["warning", "To do"])),
          ),
        ),
    harness === "agy" && missing && row("agy-install", "Google's agy", "Downloaded from Google, checked, and put in your home folder. You are asked first.", button("agy-install-go", "Install agy…", (cx) => v.do(cx, { type: "install_agy" }))),
    harness === "pi" && row("pi-restart", "After an update", "Restarts the tabs that run an older pi.", button("pi-restart-go", "Restart tabs", (cx) => v.do(cx, { type: "pi_restart_updated" }))),
    // Codex has no such restart (`update_bar` in `src/core/harness_adapters.odin`): the core refuses it
    harness === "claude" && row("claude-restart", "After an update", "Restarts the tabs that run an older one.", button("claude-restart-go", "Restart tabs", (cx) => v.do(cx, { type: "claude_restart_changed", harness, update: true }))),
  );
}

// ---- instructions ----

const HOW = [["inherit", "Only the shared ones"], ["append", "The shared ones, then its own"], ["replace", "Only its own"]];

/** Opens the instructions as they are now: the file may have changed since it was last read. */
function editInstructions(v, cx, target) {
  v.load(cx, { type: "instructions_get" }, ({ global, harnesses }, cx) => {
    const own = target === "global" ? undefined : harnesses?.[target];
    v.ask(cx, {
      title: own ? `${harnessName(target)}'s own instructions` : "Shared instructions",
      description: own ? "What this agent reads besides the shared instructions, or in their place." : "What every agent reads at the start of a session.",
      submit: "Save",
      fields: [
        ...(own ? [{ key: "mode", label: "It reads", kind: /** @type {const} */ ("choice"), value: own.mode ?? "inherit", options: HOW }] : []),
        { key: "text", label: "Instructions", kind: "area", value: (own ? own.override_text : global?.text) ?? "", optional: true },
      ],
      run: ({ mode, text }) => ({ type: "instructions_set", target, ...(own && { mode }), text, ...((own ? own.override_hash : global?.hash) && { expected_hash: own ? own.override_hash : global.hash }) }),
    });
  });
}

const LAYERS = { shared: "Shared by every agent", project: "The project's", harness_addition: "Its own, kept by Deckhand", native_unmanaged: "The agent's own file" };
const DELIVERY = { managed: "sent by Deckhand", native: "read by the agent itself", excluded: "not sent" };
/** @type {Record<string, ["success" | "warning" | "neutral", string]>} */
const WRITTEN = { fresh: ["success", "Written"], stale: ["warning", "Changed since written"] };

/** Whether a project is still the one on screen; says so when it is not: what was shown of it is then not to be acted on. */
function stillOn(v, { id }) {
  if (id === v.planTarget.id) return true;
  toast("Another project is on screen now: look at what its agents get first", "warning");
  return false;
}

/** Reads what an agent gets now in a project; the last one asked for is the one that is shown. `apply` writes the files of it too. */
function readPlan(v, cx, harness, { id, name } = v.planTarget, apply = false) {
  const own = (v.planGen += 1);
  v.do(cx, { type: "instruction_plan", project_id: id, harness, ...(apply && { apply }) }, ({ plans = [], targets = [], evidence_error }, cx) => {
    const failed = targets.find(({ status }) => status === "failed");
    if (apply) failed || evidence_error ? toast(evidence_error || failed.error || "The file could not be written", "danger") : toast("Written", "success");
    if (own === v.planGen) v.set(cx, { planned: { harness, id, name, plan: plans[0] ?? { layers: [], conflicts: [], managed_text: "" } } });
  });
}

/** Copies an agent's own file in, as `planned` shows it: the core first says where to, and is then held to what it read. */
const adoptInstructions = (v, cx, source_path, target, planned) =>
  stillOn(v, planned) &&
  v.load(cx, { type: "instructions_adopt", source_path, target }, (found, cx) => {
    if (!stillOn(v, planned)) return;
    const own = target !== "global";
    v.ask(cx, {
      title: own ? `Copy into ${harnessName(target)}'s own instructions` : "Copy into the shared instructions",
      description: facts(`From ${source_path} to ${found.dest_path}`, found.conflict && "This replaces what is there now", !found.can_archive && "The original stays: Deckhand cannot archive it"),
      submit: found.conflict ? "Replace and copy" : "Copy",
      fields: [
        ...(own ? [{ key: "mode", label: "It reads", kind: /** @type {const} */ ("choice"), value: "append", options: HOW.slice(1) }] : []),
        ...(found.can_archive ? [{ key: "original", label: "The original", kind: /** @type {const} */ ("choice"), value: "archive", options: [["archive", "Archive it (recommended)"], ["keep", "Leave it there"]] }] : []),
      ],
      run: ({ mode, original }) =>
        stillOn(v, planned)
          ? { type: "instructions_adopt", source_path, target, ...(own && { mode }), expected_digest: found.digest, archive_source: original === "archive", cleanup_symlinks: original === "archive" }
          : [],
      then: (_, cx) => v.planned && readPlan(v, cx, v.planned.harness, v.planned),
    });
  });

/** What an agent reads, in its order, and the files of its own that Deckhand could keep instead. */
function planRows(v, harness) {
  const { planned } = v;
  if (planned?.harness !== harness || planned.id !== v.planTarget.id) return [];
  const { plan, name } = planned;
  const native = plan.layers.filter(({ kind, digest, path }) => kind === "native_unmanaged" && digest && path);
  return [
    wide(
      note(`${harnessName(harness)}${name ? ` in ${name}` : ""} reads, in this order:`),
      plan.layers.map(({ kind, path, delivery, reason }, i) => note(facts(`${i + 1}. ${LAYERS[kind] ?? titled(kind)}`, path, `${DELIVERY[delivery] ?? delivery}${reason ? `: ${reason}` : ""}`))),
      plan.conflicts.map((text) => note(text, "warning")),
      plan.managed_text ? Text.new(plan.managed_text).size("sm").mono().wrap() : note("Deckhand sends no text."),
      line(
        WRITTEN[plan.evidence?.status] && pill(WRITTEN[plan.evidence.status]),
        v.manages && button(`instructions-${harness}-write`, "Write its files", (cx) => stillOn(v, planned) && readPlan(v, cx, harness, planned, true)),
        button(`instructions-${harness}-hide`, "Hide", (cx) => v.set(cx, { planned: null, planGen: v.planGen + 1 }), { variant: "ghost" }),
      ),
    ),
    v.manages &&
      native.map(({ path }, i) =>
        row(
          `instructions-native-${i}`,
          path.split("/").pop(),
          path,
          beside(
            button(`instructions-native-${i}-global`, "Copy into shared…", (cx) => adoptInstructions(v, cx, path, "global", planned)),
            button(`instructions-native-${i}-own`, "Copy into its own…", (cx) => adoptInstructions(v, cx, path, harness, planned), { variant: "ghost" }),
          ),
        ),
      ),
  ];
}

// ---- rules of mods ----

/** The agents whose setup takes rules (`apply_harness_overlay_set` in `src/core/harness_overlay.odin`). */
const RULED = ["claude", "pi", "codex"];

const askOverlay = (v, cx, now) =>
  v.ask(cx, {
    title: now ? "Edit the rule" : "Add a rule",
    description: "Changes how Deckhand installs, updates or checks one row of an agent's setup. A minimum version can only go up.",
    submit: "Save rule",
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
      button(`${id}-edit`, "Edit…", (cx) => askOverlay(v, cx, overlay), { variant: "ghost" }),
      button(`${id}-remove`, "Remove", (cx) => v.do(cx, { type: "harness_overlay_remove", overlay_id: overlay.id }), { variant: "ghost" }),
    ),
  );
}

export function harnesses(v) {
  const { s } = v;
  const all = s.harnesses ?? [];
  const h = all.find(({ id }) => id === v.harness) ?? all[0];
  const known = h && HARNESSES[h.id];
  const overlays = s.harness_overlays ?? [];
  return [
    group(
      "Coding agents",
      s.last_harness ? `A new session offers the one you started last: ${harnessName(s.last_harness)}.` : "",
      all.length === 0 && said("Looking for installed agents…"),
      all.map((one) =>
        row(
          `harness-${one.id}`,
          one.name || harnessName(one.id),
          facts(one.version, one.plan, one.chosen),
          beside(
            HARNESSES[one.id] && Icon.new(HARNESSES[one.id].icon),
            pill(harnessState(one)),
            button(`harness-${one.id}-show`, one === h ? "Shown below" : "Set up", (cx) => v.set(cx, { harness: one.id }), { variant: "ghost", disabled: one === h }),
          ),
        ),
      ),
      s.project_harnesses_invalid && row("project-harnesses", "The projects' choices cannot be read", "Their file is damaged, so projects follow the choices for every project.", button("project-harnesses-reset", "Reset them", (cx) => v.do(cx, { type: "reset_project_harnesses" }))),
    ),
    known && [setUp(v, h.id, h), known.accounts && accounts(v, h.id), starts(v, h.id, h)],
    group(
      "Atlas",
      "",
      wide(InlineEditRow.new(v.edits.agent_name).on_save((name, cx) => v.do(cx, { type: "set_agent_name", name: name.trim() }))),
      row("atlas_model", "Model", "For Atlas and the jobs that name none.", Select.new(v.selects.model).label("Atlas's model").w(260).on_change((model, cx) => v.do(cx, { type: "set_agent_model", model }))),
    ),
    group(
      "Instructions",
      "What the agents read before anything else.",
      row("instructions-global", "Shared by every agent", "", button("instructions-global-edit", "Edit…", (cx) => editInstructions(v, cx, "global"))),
      Object.entries(HARNESSES).map(([id, { name }]) => [
        row(
          `instructions-${id}`,
          name,
          HOW.find(([mode]) => mode === all.find((one) => one.id === id)?.instruction_mode)?.[1],
          beside(
            button(`instructions-${id}-plan`, "What it gets", (cx) => readPlan(v, cx, id), { variant: "ghost" }),
            button(`instructions-${id}-edit`, "Edit…", (cx) => editInstructions(v, cx, id), { variant: "ghost" }),
          ),
        ),
        planRows(v, id),
      ]),
      wide(
        note("Their own files, in an editor tab:"),
        line(FILES.map(([id, name, action]) => button(`file-${action}`, `${harnessName(id)}: ${name}`, () => (v.leave(), run(action)), { variant: "ghost" }))),
      ),
    ),
    group(
      "Setup rules",
      "Mods and agents can propose how an agent is installed or updated. None is used before you approve it.",
      overlays.map((overlay, i) => overlayRow(v, overlay, i)),
      row("overlay-new", overlays.length > 0 ? "Another rule" : "No rules", "", button("overlay-add", "Add rule…", (cx) => askOverlay(v, cx))),
    ),
  ];
}
