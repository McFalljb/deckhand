// Tools, MCP, Skills & Subagents: the library, a kind to a tab. A tool is on or off for every project, and a
// project can say otherwise; the catalog says which, and why. MCP servers and plugins are their harness's
// own: Deckhand has no command that changes them, so they are listed with the way to do it there.

import { Select, Tabs } from "deckhand-ui";
import { run, toast } from "deckhand";
import { HARNESSES, facts, harnessName, plural, titled } from "./model.js";
import { beside, button, group, line, note, pill, row, said, toggle, wide } from "./parts.js";
import { setups } from "./setups.js";
import { setting } from "./switches.js";

export const TABS = ["Skills & prompts", "MCP servers", "Extensions & plugins", "Subagents", "Mods", "Project setups"];

/** What decided, when it was not a choice: such a tool cannot be switched here. */
const FIXED = ["missing", "unsupported", "external", "restricted", "lock"];
const EXTENSIONS = ["guardrails", "shell", "agents", "model_rules", "memory", "action_items"];
const THINKING = ["off", "minimal", "low", "medium", "high", "xhigh"];

/** `a, b` or lines as a list. */
export const listed = (text) => text.split(/[,\n]/).map((one) => one.trim()).filter(Boolean);
const joined = (list) => (list ?? []).join(", ");

/** A tool's switch for the library or the project chosen above, and the way back to the library's choice. */
function activation(v, id, tool) {
  const resolution = v.tool(tool)?.resolution;
  if (!resolution) return [];
  const { project } = v;
  const set = (mode, cx) => v.do(cx, { type: "catalog_set_activations", changes: [`${project}/${tool}=${mode}`] });
  return [
    project > 0 && resolution.workspace !== "inherit" && button(`${id}-inherit`, "Use the library's", (cx) => set("inherit", cx), { variant: "ghost", disabled: !v.manages }),
    toggle(`${id}-on`, resolution.on, (on, cx) => set(on ? "on" : "off", cx), !v.manages || FIXED.includes(resolution.source)),
  ];
}

/** Why a tool is as it is, when that is not simply a choice. */
const why = (v, tool) => {
  const resolution = v.tool(tool)?.resolution;
  return resolution && FIXED.includes(resolution.source) ? resolution.reason : "";
};

/** The catalog's own tools of a kind: what is in no list of the core's settings. */
function library(v, kind, title, hint, ...more) {
  const found = (v.catalog?.tools ?? []).filter((tool) => tool.resolution.kind === kind);
  if (found.length === 0 && !more.some(Boolean)) return [];
  return group(
    title,
    hint,
    found.map(({ name, owner, origin, resolution }, i) =>
      row(
        `${kind}-${i}`,
        name,
        facts(owner, origin, why(v, resolution.id)),
        beside(kind === "prompts" && origin?.startsWith("/") && button(`${kind}-${i}-open`, "Open", (cx) => v.do(cx, { type: "open_file", path: origin }, () => v.leave()), { variant: "ghost" }), activation(v, `${kind}-${i}`, resolution.id)),
      ),
    ),
    more,
  );
}

// ---- skills ----

const askSkill = (v, cx) =>
  v.ask(cx, {
    title: "New skill",
    description: "A skill is a set of steps an agent reads when it needs them. It wants two numbered steps or more, and a section on Error Recovery.",
    submit: "Add skill",
    fields: [
      { key: "name", label: "Name", hint: "Lower-case letters, digits, - and _." },
      { key: "description", label: "When to use it" },
      { key: "body", label: "Steps", kind: "area", value: "1. \n2. \n\n## Error Recovery\n" },
    ],
    run: ({ name, description, body }) => ({ type: "skill_write", op: "add", name, description, body }),
  });

/** Opens a skill as its file is now, and saves it only over that. */
const editSkill = (v, cx, skill) =>
  v.load(cx, { type: "skill_list", edit_path: skill.path }, ({ edit }, cx) =>
    v.ask(cx, {
      title: `Edit ${skill.name}`,
      submit: "Save skill",
      fields: [
        { key: "description", label: "When to use it", value: edit.description },
        { key: "body", label: "Steps", kind: "area", value: edit.text },
      ],
      run: ({ description, body }) => ({ type: "skill_write", op: "update", name: skill.name, description, body, expected_version: edit.version, expected_path: edit.path, expected_hash: edit.hash }),
    }),
  );

const shareSkill = (v, cx, skill) =>
  v.load(cx, { type: "skill_list", edit_path: skill.path }, ({ edit }, cx) =>
    v.ask(cx, {
      title: `Who gets ${skill.name}`,
      description: edit.scope_invalid ? "Its rules cannot be read. Saving replaces them all." : "Written in the skill's own file. Where it does not apply, it cannot be turned on.",
      submit: "Save",
      fields: [
        { key: "harnesses", label: "Agents", hint: `Of ${Object.keys(HARNESSES).join(", ")}. Empty is all of them.`, value: joined(edit.harnesses), optional: true },
        { key: "projects", label: "Projects", hint: "Their folders, with commas between. Empty is all of them.", value: joined(edit.projects), optional: true },
      ],
      run: ({ harnesses, projects }) => ({
        type: "skill_set_scope", name: skill.name, harnesses: listed(harnesses).join(","), projects: listed(projects).join(","),
        expected_version: edit.version, expected_path: edit.path, expected_hash: edit.hash,
      }),
    }),
  );

/** Copies a harness's own skill in: the core first says what it would copy, and is then held to that. */
const adoptSkill = (v, cx, skill) =>
  v.load(cx, { type: "skill_adopt", source_path: skill.path }, (found, cx) =>
    v.ask(cx, {
      title: `Copy ${skill.name} into Deckhand`,
      description: `Deckhand manages the copy and shares it with every agent. ${plural(found.file_count ?? 0, "more file")} ${found.file_count === 1 ? "goes" : "go"} with it.`,
      submit: "Copy skill",
      fields: [
        { key: "name", label: "Name", value: found.slug ?? "" },
        { key: "projects", label: "Projects", hint: "Their folders, with commas between. Empty is all of them.", optional: true },
        ...(found.can_archive ? [{ key: "original", label: "The original", kind: /** @type {const} */ ("choice"), value: "archive", options: [["archive", "Archive it (recommended)"], ["keep", "Leave it there"]] }] : []),
      ],
      run: ({ name, projects, original }) => ({
        type: "skill_adopt", source_path: skill.path, name, projects: listed(projects).join(","), expected_digest: found.digest, archive_source: original === "archive", cleanup_symlinks: original === "archive",
      }),
    }),
  );

function verified(v, id, skill) {
  const found = v.verified;
  if (found?.name !== skill.name) return [];
  const checks = (found.checks ?? []).map((words) => words.join(" "));
  const absent = found.commands_missing ?? [];
  const root = v.s.subagent_project;
  const again = (cx) => v.do(cx, { type: "skill_verify", name: skill.name, project_root: root, run_checks: true, confirm_digest: found.checks_digest }, (data, cx) => v.set(cx, { verified: data }));
  return [
    note(facts(found.lint_ok ? "It is well formed" : "It is not well formed", titled(found.status), absent.length > 0 && `Commands that are not here: ${absent.join(", ")}`), found.lint_ok ? "muted" : "danger"),
    checks.length > 0 && note(`Its checks: ${checks.join("; ")}`),
    checks.length > 0 && root && [note(`They run as you, in a copy of ${root}, and can reach your files and the network.`, "warning"), line(button(`${id}-run`, "Run the checks", again))],
  ];
}

function skillRows(v, skill, i) {
  const native = skill.source === "native";
  const id = `skill-${i}`;
  const open = v.unfolded === id;
  const archived = skill.status === "archived";
  const at = { name: skill.name, expected_version: skill.version };
  const send = (request) => (cx) => v.do(cx, request);
  const quiet = /** @type {const} */ ({ variant: "ghost" });
  const actions = native
    ? [
        button(`${id}-adopt`, "Copy into Deckhand…", (cx) => adoptSkill(v, cx, skill)),
        button(`${id}-remove`, "Remove…", (cx) => v.confirm(cx, { title: `Remove ${skill.name}?`, message: `${harnessName(skill.harness)} no longer has it. A copy is kept, to restore it from.`, label: "Remove", command: { type: "skill_remove", kind: "native", source_path: skill.path } }), quiet),
      ]
    : [
        !archived && [button(`${id}-edit`, "Edit…", (cx) => editSkill(v, cx, skill)), button(`${id}-share`, "Who gets it…", (cx) => shareSkill(v, cx, skill))],
        skill.enabled || archived
          ? button(`${id}-archive`, archived ? "Restore" : "Archive", send({ type: "skill_write", op: archived ? "unarchive" : "archive", ...at }))
          : button(`${id}-activate`, "Activate", send({ type: "skill_graduate", ...at })),
        !archived && button(`${id}-lock`, skill.locked ? "Unlock" : "Lock", send({ type: "skill_write", op: "update", ...at, ...(skill.locked ? { unlock: true } : { locked: true }) }), quiet),
        !skill.trusted && button(`${id}-trust`, "Trust its files", send({ type: "skill_trust_assets", name: skill.name })),
        button(`${id}-verify`, "Check it", (cx) => v.do(cx, { type: "skill_verify", name: skill.name, ...(v.s.subagent_project && { project_root: v.s.subagent_project }) }, (data, cx) => v.set(cx, { verified: data })), quiet),
        button(
          `${id}-remove`,
          archived ? "Delete for good…" : "Remove…",
          (cx) =>
            v.confirm(cx, {
              title: archived ? `Delete ${skill.name} for good?` : `Remove ${skill.name}?`,
              message: archived ? "The skill and its files are deleted. This cannot be undone." : "No agent gets it any more. A copy is kept, to restore it from.",
              label: archived ? "Delete" : "Remove",
              command: archived ? { type: "skill_purge", ...at } : { type: "skill_remove", kind: "deckhand", ...at },
            }),
          quiet,
        ),
      ];
  /** @type {["neutral" | "success" | "danger" | "info", string]} */
  const state = native ? ["neutral", harnessName(skill.harness)] : archived ? ["neutral", "Archived"] : skill.scope_invalid ? ["danger", "Unreadable rules"] : skill.enabled ? ["success", "Active"] : ["info", "Draft"];
  return [
    row(
      id,
      skill.name,
      facts(skill.description, why(v, `skill:${skill.name}`)),
      beside(!native && !skill.trusted && pill(["warning", "Files changed"]), pill(state), button(`${id}-more`, open ? "Less" : "More", (cx) => v.unfold(id, cx), quiet), !native && !archived && activation(v, id, `skill:${skill.name}`)),
    ),
    open &&
      wide(
        note(facts(skill.path, skill.version > 0 && `Version ${skill.version}`, skill.locked && "Locked", !native && `Agents: ${skill.harness || "all"}`, skill.projects?.length > 0 && `Projects: ${joined(skill.projects)}`)),
        v.manages && line(actions),
        verified(v, id, skill),
      ),
  ];
}

/** Copies in every skill of the agents' own that Deckhand does not have. */
const adoptSkills = (v, cx) =>
  v.load(cx, { type: "skills_adopt_all" }, ({ digest, items = [] }, cx) =>
    v.ask(cx, {
      title: "Copy every skill into Deckhand",
      description: facts(plural(items.length, "skill"), items.map(({ slug }) => slug).join(", ")),
      submit: "Copy skills",
      fields: [{ key: "original", label: "The originals", kind: "choice", value: "archive", options: [["archive", "Archive them where possible (recommended)"], ["keep", "Leave them there"]] }],
      check: () => (items.length > 0 ? "" : "There is none to copy."),
      run: ({ original }) => ({ type: "skills_adopt_all", expected_digest: digest, archive_source: original === "archive", cleanup_symlinks: original === "archive" }),
    }),
  );

/** Skills whose files changed since they were trusted: no agent gets those files until then. */
const trustSkills = (v, cx, count) =>
  v.confirm(cx, {
    title: "Trust every changed file?",
    message: `${plural(count, "skill")} ${count === 1 ? "has" : "have"} files that changed since you trusted them. Agents can read and run them after this.`,
    label: "Trust all",
    command: { type: "skills_trust_all" },
    then: ({ trusted_count = 0, failed = [] }) =>
      failed.length > 0 ? toast(`Not trusted: ${failed.map(({ name, error }) => `${name} (${error})`).join(", ")}`, "danger") : toast(`${plural(trusted_count, "skill")} trusted`, "success"),
  });

const askPrompt = (v, cx) => {
  const { project } = v;
  v.ask(cx, {
    title: "New prompt",
    description: "A prompt is a file of its own, which opens in an editor tab.",
    submit: "Create prompt",
    fields: [
      { key: "name", label: "Name", hint: "Lower-case letters, digits and -." },
      { key: "harness", label: "Agent", kind: "choice", value: "pi", options: ["pi", "claude"].map((id) => [id, harnessName(id)]) },
      { key: "scope", label: "For", kind: "choice", value: "global", options: [["global", "Every project"], ...(project ? [["project", "The project chosen above"]] : [])] },
    ],
    run: ({ name, harness, scope }) => ({ type: "prompt_create", name, harness, scope, ...(scope === "project" && { project_id: project }) }),
    then: ({ path }, cx) => path && v.do(cx, { type: "open_file", path }, () => v.leave()),
  });
};

/** What was removed and can come back. */
const removed = (v) => {
  const backups = (v.backups?.adoptions ?? []).filter(({ kind, restored }) => !restored && (kind === "skill_removed" || kind === "native_skill_removed"));
  if (backups.length === 0) return [];
  return group(
    "Removed",
    "",
    backups.map(({ id, source_path }, i) =>
      row(
        `removed-${i}`,
        source_path.split("/").pop(),
        source_path,
        beside(
          button(`removed-${i}-restore`, "Restore", (cx) => v.do(cx, { type: "adoption_restore", id })),
          button(`removed-${i}-purge`, "Delete for good…", (cx) => v.confirm(cx, { title: "Delete this copy for good?", message: `${source_path} can then not come back.`, label: "Delete", command: { type: "adoption_purge", id } }), { variant: "ghost" }),
        ),
      ),
    ),
  );
};

function skills(v) {
  const all = (v.s.skills ?? []).map((skill, i) => ({ ...skill, i }));
  const rows = (keep) => all.filter(keep).map((skill) => skillRows(v, skill, skill.i));
  const mine = rows((skill) => skill.source !== "native");
  const found = rows((skill) => skill.source === "native" && skill.enabled);
  const changed = all.filter((skill) => skill.source !== "native" && skill.status !== "archived" && !skill.trusted).length;
  return [
    group(
      "Shared skills",
      "One copy, for every agent.",
      mine.length === 0 && said("No skills yet."),
      mine,
      v.manages && changed > 0 && row("skills-changed", "Changed files", `${plural(changed, "skill")} with files you have not trusted yet.`, button("skills-trust-all", "Trust all…", (cx) => trustSkills(v, cx, changed))),
      v.manages && row("skill-new", "New skill", "", button("skill-add", "Write a skill…", (cx) => askSkill(v, cx))),
    ),
    found.length > 0 && group("In the agents' own folders", "Copy one into Deckhand to share it.", found, v.manages && row("skills-all", "All of them", "", button("skills-adopt-all", "Copy all…", (cx) => adoptSkills(v, cx)))),
    v.manages && removed(v),
    library(v, "prompts", "Prompts", "What you can start with a word in an agent.", v.manages && row("prompt-new", "New prompt", "", button("prompt-add", "Write a prompt…", (cx) => askPrompt(v, cx)))),
  ];
}

// ---- what the harnesses keep themselves ----

/** How each harness is told of a server. */
const MCP = {
  claude: ["claude mcp add --scope user <name> -- <command>", "claude mcp remove --scope user <name>"],
  codex: ["codex mcp add <name> -- <command>", "codex mcp remove <name>"],
};

function mcp(v) {
  const servers = v.s.mcp_servers ?? [];
  const by = Object.keys(HARNESSES).filter((id) => MCP[id] || servers.some((server) => server.harness === id));
  return by.map((harness) =>
    group(
      `${harnessName(harness)}'s MCP servers`,
      `Kept in ${harnessName(harness)}'s own settings, which only it changes.`,
      servers.filter((server) => server.harness === harness).length === 0 && said("None."),
      servers
        .map((server, i) => ({ ...server, i }))
        .filter((server) => server.harness === harness)
        .map((server) => row(`mcp-${server.i}`, server.name, facts(server.account, server.origin), pill(["neutral", server.transport || "Server"]))),
      MCP[harness] &&
        row(
          `mcp-${harness}-how`,
          "Add or remove one",
          "In a terminal. Fill in the name and the command.",
          beside(MCP[harness].map((command, i) => button(`mcp-${harness}-${i ? "remove" : "add"}`, i ? "Copy remove command" : "Copy add command", (cx) => cx.write_to_clipboard(command), { variant: "ghost" }))),
        ),
      harness === "claude" && row("mcp-claude-file", "Its settings", "", button("mcp-claude-open", "Open settings.json", () => (v.leave(), run("edit_claude_settings")), { variant: "ghost" })),
    ),
  );
}

function plugins(v) {
  const all = v.s.plugins ?? [];
  return [
    group("Deckhand's extensions for pi", "Loaded with every pi tab.", EXTENSIONS.map((name) => setting(v, `pi_ext_${name}`, { disabled: !v.manages }))),
    library(v, "extensions", "Other extensions", ""),
    group(
      "Plugins",
      "Kept by the agent they belong to: /plugin in Claude Code, and Codex's own settings.",
      all.length === 0 && said("None installed."),
      all.map((plugin, i) => row(`plugin-${i}`, plugin.name, facts(harnessName(plugin.harness), plugin.account), pill(plugin.enabled ? ["success", "On"] : ["neutral", "Off"]))),
    ),
  ];
}

// ---- subagents ----

/** Where a profile is, as every command about it takes it. */
const at = (profile) => ({ role: profile.role || profile.id, scope: profile.scope, project_cwd: profile.project_cwd ?? "" });

const places = (v) => [["global", "Every project"], ...(v.s.subagent_project ? [["project", v.s.subagent_project]] : [])];
const placed = (v, scope) => (scope === "project" ? { scope, project_cwd: v.s.subagent_project } : { scope: "global" });

const askProfile = (v, cx, template = "blank") =>
  v.ask(cx, {
    title: "New subagent",
    submit: "Create",
    fields: [
      { key: "slug", label: "Name", hint: "Lower-case letters, digits and -." },
      { key: "description", label: "What it is for", optional: true },
      { key: "template", label: "Start from", kind: "choice", value: template, options: [["blank", "Nothing"], ...(v.s.subagent_templates ?? []).filter(({ id }) => id !== "blank").map(({ id, title }) => [id, title])] },
      { key: "scope", label: "For", kind: "choice", value: "global", options: places(v) },
    ],
    run: ({ slug, description, template, scope }) => ({ type: "subagent_profile_create", slug, template, ...placed(v, scope), ...(description && { description }) }),
  });

/** The rules of a profile's file, and of what kind each is. */
const RULES = { description: "", model: "", mode: "", thinking: "", harnesses: [], tools: [], skills: [], mcp_servers: [] };

/** What is sent for a profile that was edited: the prompt under the rules it had, and only the rules that changed. */
export function profileChange(edit, values) {
  const changed = Object.entries(RULES).filter(([key, kind]) => values[key] !== (Array.isArray(kind) ? joined(edit[key]) : (edit[key] ?? "")));
  // the core takes a list without entries as no change: a blank one empties it
  const rules = changed.map(([key, kind]) => [key, Array.isArray(kind) ? (listed(values[key]).length > 0 ? listed(values[key]) : [""]) : values[key]]);
  return { type: /** @type {const} */ ("subagent_profile_set"), ...at(edit), text: `${edit.frontmatter ?? ""}${values.text}`, expected_hash: edit.hash, expected_path: edit.path, ...Object.fromEntries(rules) };
}

/** Opens a profile as its file is now, and saves it only over that. */
const editProfile = (v, cx, profile) =>
  v.load(cx, { type: "subagent_profiles_get", edit_path: profile.path }, ({ edit }, cx) => {
    const thinking = [...new Set(["", ...THINKING, edit.thinking ?? ""])];
    v.ask(cx, {
      title: `Edit ${profile.name}`,
      submit: "Save",
      fields: [
        { key: "text", label: "Prompt", kind: "area", value: edit.text },
        { key: "description", label: "What it is for", value: edit.description ?? "", optional: true },
        { key: "mode", label: "It may", kind: "choice", value: edit.mode ?? "", options: [["", "What its agent allows"], ["writer", "Write files"], ["read-only", "Only read"]], optional: true },
        { key: "model", label: "Model", hint: "Empty is the one of the session that starts it.", value: edit.model ?? "", optional: true },
        { key: "thinking", label: "Thinking", kind: "choice", value: edit.thinking ?? "", options: thinking.map((level) => [level, titled(level) || "The model's own"]), optional: true },
        { key: "harnesses", label: "Agents", hint: "With commas between. Empty is all of them.", value: joined(edit.harnesses), optional: true },
        { key: "tools", label: "Tools", value: joined(edit.tools), optional: true },
        { key: "skills", label: "Skills", value: joined(edit.skills), optional: true },
        { key: "mcp_servers", label: "MCP servers", value: joined(edit.mcp_servers), optional: true },
      ],
      run: (values) => profileChange(edit, values),
    });
  });

const cloneProfile = (v, cx, profile) => {
  const { role, scope, project_cwd } = at(profile);
  v.ask(cx, {
    title: `Copy ${profile.name}`,
    submit: "Copy",
    fields: [
      { key: "slug", label: "Name of the copy", hint: "Lower-case letters, digits and -." },
      { key: "scope", label: "For", kind: "choice", value: "global", options: places(v) },
    ],
    run: (values) => ({ type: "subagent_profile_clone", source_role: role, source_scope: scope, source_project_cwd: project_cwd, target_slug: values.slug, ...placed(v, values.scope) }),
  });
};

const adoptProfile = (v, cx, native) =>
  v.ask(cx, {
    title: native ? `Copy ${native.name} into Deckhand` : "Copy every subagent into Deckhand",
    description: native ? "Deckhand manages the copy and shares it with every agent." : "The ones in the agents' own folders. Those Deckhand has already are left out.",
    submit: "Copy",
    fields: [
      { key: "scope", label: "For", kind: "choice", value: "global", options: places(v) },
      { key: "original", label: "The original", kind: "choice", value: native && !native.can_archive ? "keep" : "archive", options: [...(native && !native.can_archive ? [] : [["archive", "Archive it (recommended)"]]), ["keep", "Leave it there"]] },
    ],
    run: ({ scope, original }) => {
      const how = { ...placed(v, scope), archive_native: original === "archive" };
      return native ? { type: "subagent_adopt", source_path: native.path, ...how } : { type: "subagents_adopt_all", ...how };
    },
  });

function profileRows(v, profile, i) {
  const id = `profile-${i}`;
  const open = v.unfolded === id;
  const own = at(profile);
  const tool = profile.scope === "project" ? `profile:project:${profile.id}` : `subagent:${profile.id}`;
  const quiet = /** @type {const} */ ({ variant: "ghost" });
  const actions = profile.archived
    ? [
        button(`${id}-restore`, "Restore", (cx) => v.do(cx, { type: "subagent_profile_archive", ...own, archived: false })),
        button(`${id}-purge`, "Delete for good…", (cx) => v.confirm(cx, { title: `Delete ${profile.name} for good?`, message: "This cannot be undone.", label: "Delete", command: { type: "subagent_profile_purge", ...own } }), quiet),
      ]
    : [
        profile.path && button(`${id}-edit`, "Edit…", (cx) => editProfile(v, cx, profile)),
        button(`${id}-clone`, "Copy…", (cx) => cloneProfile(v, cx, profile)),
        profile.builtin && profile.customized && button(`${id}-reset`, "Reset…", (cx) => v.confirm(cx, { title: `Reset ${profile.name}?`, message: "Your prompt and rules are replaced by the ones it came with.", label: "Reset", command: { type: "subagent_profile_set", ...own, reset: true, expected_hash: profile.hash, expected_path: profile.path } }), quiet),
        !profile.builtin && button(`${id}-archive`, "Archive", (cx) => v.do(cx, { type: "subagent_profile_archive", ...own, archived: true, ...(profile.hash && { expected_hash: profile.hash }) }), quiet),
      ];
  return [
    row(
      id,
      profile.name,
      facts(profile.description, why(v, tool)),
      beside(
        profile.pi_native_wins && pill(["warning", "pi uses its own"]),
        pill(["neutral", profile.archived ? "Archived" : profile.scope === "project" ? "Project" : profile.builtin ? (profile.customized ? "Changed" : "Built in") : "Yours"]),
        button(`${id}-more`, open ? "Less" : "More", (cx) => v.unfold(id, cx), quiet),
        !profile.archived && activation(v, id, tool),
      ),
    ),
    open &&
      wide(
        note(facts(profile.path, profile.mode && titled(profile.mode), profile.model && `Model: ${profile.model}`, profile.thinking && `Thinking: ${profile.thinking}`, profile.harnesses?.length > 0 && `Agents: ${profile.harnesses.map(harnessName).join(", ")}`, profile.estimated_tokens > 0 && `About ${profile.estimated_tokens} tokens`)),
        v.manages && line(actions),
      ),
  ];
}

function subagents(v) {
  const profiles = v.s.subagent_profiles ?? [];
  const natives = v.s.subagent_native ?? [];
  const templates = (v.s.subagent_templates ?? []).filter(({ id }) => id !== "blank");
  return [
    group(
      "Subagents",
      "The roles an agent can hand work to.",
      profiles.map((profile, i) => profileRows(v, profile, i)),
      v.manages && row("profile-new", "New subagent", "", button("profile-add", "Create…", (cx) => askProfile(v, cx))),
    ),
    v.manages && templates.length > 0 && group("Templates", "A prompt and rules to start from.", templates.map(({ id, title, description }) => row(`template-${id}`, title, description, button(`template-${id}-use`, "Use…", (cx) => askProfile(v, cx, id), { variant: "ghost" })))),
    natives.length > 0 &&
      group(
        "In the agents' own folders",
        "Copy one into Deckhand to share it.",
        natives.map((native, i) =>
          row(
            `native-${i}`,
            native.name,
            facts(harnessName(native.harness), native.path),
            native.already_in_deckhand ? pill(["success", "Copied"]) : button(`native-${i}-adopt`, "Copy into Deckhand…", (cx) => adoptProfile(v, cx, native), { disabled: !v.manages }),
          ),
        ),
        v.manages && natives.some((native) => !native.already_in_deckhand) && row("native-all", "All of them", "", button("native-adopt-all", "Copy all…", (cx) => adoptProfile(v, cx))),
      ),
  ];
}

// ---- mods ----

/** @type {Record<string, ["neutral" | "success" | "warning" | "danger", string]>} */
const MOD_STATE = {
  loaded: ["success", "On"],
  pending_approval: ["warning", "Needs your approval"],
  out_of_band: ["warning", "Changed outside Deckhand"],
  disabled: ["neutral", "Off"],
  disabled_blame: ["danger", "Stopped after errors"],
  error: ["danger", "Error"],
};

/**
 * What turns a mod on, when that takes an approval; "" when it does not. No script may send one
 * (`refusal` in `window/src/host.rs`): the user gives it in Deckhand's own prompt.
 */
const approval = ({ status, waiting_approval }) =>
  waiting_approval || status === "pending_approval" ? "Deckhand asks you itself before this version runs." : status === "disabled" || status === "disabled_blame" ? "It runs again after you approve it in Deckhand's own prompt." : "";

function modRow(v, mod, i) {
  const id = `mod-${i}`;
  const waits = approval(mod);
  const caps = (mod.waiting_approval ? mod.pending_caps : mod.caps) ?? [];
  return row(
    id,
    mod.name || mod.id,
    facts(mod.version, mod.description, caps.length > 0 && `May use: ${caps.join(", ")}`, waits),
    beside(
      pill(MOD_STATE[mod.waiting_approval && mod.status === "loaded" ? "pending_approval" : mod.status] ?? ["neutral", titled(mod.status)]),
      waits && button(`${id}-page`, "Show in Mods", () => (v.leave(), run("show_mods"))),
      v.manages && [
        !["disabled", "disabled_blame"].includes(mod.status) && button(`${id}-off`, "Turn off", (cx) => v.do(cx, { type: "mod_disable", id: mod.id })),
        mod.has_previous && button(`${id}-revert`, "Go back a version", (cx) => v.do(cx, { type: "mod_revert", id: mod.id }), { variant: "ghost" }),
      ],
    ),
  );
}

function mods(v) {
  const all = v.mods.value ?? {};
  const paused = v.s.safety?.mods_paused === true;
  const send = (request, then) => (cx) => v.do(cx, request, then);
  return [
    group(
      "Mods",
      "Scripts that add to Deckhand. None runs before you approve it, and again after it changes. Deckhand asks for that itself, in a prompt no script can answer.",
      setting(v, "mods_enabled", { disabled: !v.manages }),
      setting(v, "mod_allow_hide_rows", { disabled: !v.manages }),
      row("mods-paused", "Every mod", paused ? "Paused by you." : "", button("mods-pause", paused ? "Resume" : "Pause", send({ type: "set_mods_paused", paused: !paused }), { disabled: paused && !v.manages })), // to pause them is anyone's
      row(
        "mods-care",
        "Reload and check",
        "A check finds mods that changed outside Deckhand.",
        beside(
          button("mods-reload", "Reload all", send({ type: "mod_reload" }), { disabled: !v.manages }),
          button("mods-check", "Check", send({ type: "mod_check" }, ({ checked, out_of_band }, cx) => v.set(cx, { checked: facts(`${checked ?? 0} checked`, `${out_of_band?.length ?? 0} changed outside Deckhand`) }))),
          button("mods-safe", "Restart without mods…", (cx) => v.confirm(cx, { title: "Restart without mods?", message: "Every mod stops now and stays paused until you resume it.", label: "Restart without mods", command: { type: "restart_without_mods" } }), { variant: "ghost" }),
        ),
      ),
      v.checked && said(v.checked),
    ),
    group(
      "Installed",
      "",
      all.error && said(all.error, "danger"),
      !(all.items?.length > 0) && said("No mods installed."),
      (all.items ?? []).map((mod, i) => modRow(v, mod, i)),
    ),
  ];
}

export function tools(v) {
  const { project, catalog } = v;
  const managed = project ? catalog?.managed_only_here : catalog?.managed_only_default ? "on" : "off";
  const policy = (cx, managed_only) => v.do(cx, { type: "catalog_set_policy", project_id: project, managed_only });
  return [
    group(
      "Where",
      v.manages ? "" : "Tools can be changed only at the Mac that Deckhand runs on.",
      row("tools-scope", "Show for", "What a project does not choose follows the library.", Select.new(v.scope).label("Show the tools for").w(260).on_change((_, cx) => v.show("tools", cx))),
      catalog?.error
        ? said(catalog.error, "danger")
        : row(
            "tools-policy",
            "Only what Deckhand assigns",
            "Agents leave out the tools they find by themselves.",
            beside(
              project > 0 && managed !== "inherit" && button("tools-policy-inherit", "Use the library's", (cx) => policy(cx, "inherit"), { variant: "ghost", disabled: !v.manages }),
              toggle("tools-policy-on", catalog?.managed_only_effective, (on, cx) => policy(cx, on ? "on" : "off"), !v.manages),
            ),
          ),
    ),
    Tabs.new("tool-kinds", TABS).index(v.tab).on_select((tab, cx) => v.set(cx, { tab, unfolded: "", verified: null })),
    [skills, mcp, plugins, subagents, mods, setups][v.tab](v),
  ];
}
