// Tool Library: skills, prompts, MCP servers, extensions, subagents, mods and setups, a kind to a tab. A tool is on or off for every project, and a
// project can say otherwise; the catalog says which, and why. MCP servers and plugins are their harness's
// own: Deckhand has no command that changes them, so they are listed with the way to do it there.

import { SearchInput, Select, Stack, Text, Tooltip } from "deckhand-ui";
import { run, toast } from "deckhand";
import { openFile } from "./files.js";
import { HARNESSES, TABS, facts, harnessName, nameOf, plural, titled } from "./model.js";
import { beside, button, group, line, note, paged, parts, pill, row, said, spot, toggle, wide } from "./parts.js";
import { setups } from "./setups.js";
import { isThere, projectFields, projectsIn } from "./sharing.js";
import { setting } from "./switches.js";

/** What decided, when it was not a choice: such a tool cannot be switched here. */
const FIXED = ["missing", "unsupported", "external", "restricted", "lock"];
const EXTENSIONS = ["guardrails", "shell", "agents", "model_rules", "memory", "action_items"];
const THINKING = ["off", "minimal", "low", "medium", "high", "xhigh"];

/** `a, b` or lines as a list. */
export const listed = (text) => text.split(/[,\n]/).map((one) => one.trim()).filter(Boolean);
const joined = (list) => (list ?? []).join(", ");

/** What decided whether a tool is on, for the library or the project chosen above. */
const SOURCES = { global: "Library default", workspace: "Set for this project", template: "From its setup", lock: "Protected in the library", restricted: "Not allowed here", external: "Managed by the harness", missing: "Missing", unsupported: "Not supported by this harness" };

/** What a tool's running tab has of it. */
const RUNTIME = { confirmed_loaded: "Loaded", pending_reload: "Reload to use", restart_required: "Restart to use" };

// ---- what a page is drawn from ----

/** @typedef {ReturnType<typeof reading>} Reading */

/**
 * What every row asks for, read once for each time a page is drawn. A control's value is asked of the window, and
 * a project is looked for among all of them: neither belongs in a loop over the tools. Only for drawing: a handler
 * runs later, and asks `v`.
 */
export function reading(v) {
  const words = v.finder.value().trim().toLowerCase().split(/\s+/).filter(Boolean);
  const harness = v.filters.harness.value() ?? "";
  const state = v.filters.state.value() ?? "all";
  const { project, scoped, catalog, byId } = v;
  return {
    words, harness, state, project, scoped, catalog,
    filtered: words.length > 0 || harness !== "" || state !== "all",
    /** The projects' names, by their folders. @type {Map<string, string>} */
    names: new Map(v.localProjects().map((project) => [project.cwd, nameOf(project)])),
    /** A tool of the catalog by its id. */
    tool: (id) => byId.get(id),
  };
}

// ---- finding one ----

/** Whether a tool is one of those looked for. `tool` is its id in the catalog; what is not known of it leaves it in. @param {Reading} now */
function keeps(now, { name, path = "", projects = [], harnesses = [], tool = "", archived = false, review = false, local = false, native = false }) {
  if (!now.filtered) return true;
  if (now.words.length > 0) {
    const about = [name, path, ...projects, ...projects.map((path) => now.names.get(path) ?? "")].join(" ").toLowerCase();
    if (!now.words.every((word) => about.includes(word))) return false;
  }
  if (now.harness && harnesses.length > 0 && !harnesses.includes(now.harness)) return false;
  const on = now.tool(tool)?.resolution.on === true;
  return { all: true, on: on && !archived, off: !on && !archived && !native, library: !local && !native && !archived, local, review, archived }[now.state] ?? true;
}

const clear = (v, cx) => {
  v.finder.set_value("");
  v.filters.state.set_value("all");
  v.filters.harness.set_value("");
  v.sift(cx);
};

const filters = (v) => [
  SearchInput.new(v.finder).label("Find a tool").flex_1().min_w(180),
  Select.new(v.filters.harness).label("Harness").w(150).on_change((_, cx) => void v.sift(cx)),
  Select.new(v.filters.state).label("Show").w(140).on_change((_, cx) => void v.sift(cx)),
];

/** What a card says when it has nothing: that there is none, or that the filters hide them. */
const none = (now, text) => said(now.filtered ? "None that the filters leave." : text);

// ---- one tool in every project ----

/** Shows where a tool is on, and why, or hides it. */
const follow = (v, cx, tool) => {
  if (v.tracing === tool) return v.set(cx, { tracing: "", traced: null });
  v.set(cx, { traced: null });
  v.trace(tool);
};

const projectsButton = (v, now, id, tool) => now.tool(tool) && button(`${id}-trace`, v.tracing === tool ? "Hide projects" : "Projects…", (cx) => follow(v, cx, tool), { variant: "ghost" });

/** Why a tool is on or off where it is shown, step by step, and a switch for it in each project. */
function traced(v, tool) {
  if (v.tracing !== tool) return [];
  const found = v.traced?.tool === tool ? v.traced : null;
  if (!found) return wide(note("Reading where it is on…"));
  if (found.error) return said(found.error, "danger");
  const library = found.in.find(({ workspace }) => workspace === "")?.resolution;
  const here = v.scoped ? (found.in.find(({ workspace }) => workspace === v.scoped.cwd)?.resolution ?? library) : library;
  const set = (project, mode) => (cx) => v.do(cx, { type: "catalog_set_activations", changes: [`${project}/${tool}=${mode}`] });
  return wide(
    Text.new(`Why is it ${here?.on ? "on" : "off"}${v.scoped ? ` in ${v.scoped.name}` : " in the library"}?`).weight("medium"),
    (here?.steps ?? []).map(({ step, outcome }, i) => note(`${i + 1}. ${titled(step)}: ${outcome}`)),
    here && note(facts(SOURCES[here.source], here.reason, here.next_action)),
    Text.new("In each project").weight("medium"),
    v.localProjects()
      .filter((project) => project.cwd)
      .map((project) => {
        const own = found.in.find(({ workspace }) => workspace === project.cwd)?.resolution ?? { ...library, workspace: "inherit" };
        const fixed = FIXED.includes(own.source);
        return line(
          toggle(`trace-${project.id}-on`, own.on, (on, cx) => set(project.id, on ? "on" : "off")(cx), !v.manages || fixed),
          Text.new(nameOf(project)).flex_1().min_w_0().truncate(),
          Text.new(SOURCES[own.source] ?? titled(own.source ?? "")).size("sm").ink("muted"),
          own.workspace !== "inherit" && !fixed && button(`trace-${project.id}-inherit`, "Use the library's", set(project.id, "inherit"), { variant: "ghost", disabled: !v.manages }),
        );
      }),
    v.localProjects().length === 0 && note("No projects yet."),
  );
}

// ---- the projects beside each other ----

/** Every tool of the kinds on a tab, with where it is on. */
function comparison(v, now, kinds) {
  if (!v.comparing) return [];
  const { compared: found } = v;
  const name = (path) => now.names.get(path) || path.split("/").pop();
  const places = (found?.workspaces ?? []).slice(1);
  const rows = (found?.tools ?? []).filter(({ id, differs }) => {
    const tool = now.tool(id);
    return tool && kinds.includes(tool.resolution.kind) && (differs || !v.differing) && keeps(now, { name: tool.name, path: tool.origin, tool: id });
  });
  return group(
    "Projects compared",
    "Projects with choices of their own. The others follow the library.",
    row("compare-differing", "Only differences", "Leave out what is the same everywhere.", toggle("compare-differing-on", v.differing, (differing, cx) => v.set(cx, { differing, pages: {} }))),
    !found && said("Reading every project…"),
    found?.error && said(found.error, "danger"),
    found && !found.error && places.length === 0 && said("No project has choices of its own yet."),
    found && places.length > 0 && rows.length === 0 && said(v.differing ? "These tools are the same in every project." : "None."),
    places.length > 0 &&
      paged(v, "compare", rows, ({ id, in: cells, global_on, differs }, i) =>
        row(
          `compare-${i}`,
          now.tool(id).name,
          facts(`Library: ${global_on ? "on" : "off"}`, ...cells.map(({ on, source }, at) => `${name(places[at])}: ${on ? "on" : "off"}${source === "global" ? "" : ` (${(SOURCES[source] ?? source).toLowerCase()})`}`)),
          pill(differs ? ["warning", "Differs"] : ["neutral", "Same"]),
        ),
      ),
  );
}

/** A tool's switch for the library or the project chosen above, and the way back to the library's choice. */
export function activation(v, now, id, tool) {
  const resolution = now.tool(tool)?.resolution;
  if (!resolution) return [];
  const { project } = now;
  const set = (mode, cx) => v.do(cx, { type: "catalog_set_activations", changes: [`${project}/${tool}=${mode}`] });
  return [
    project > 0 && resolution.workspace !== "inherit" && button(`${id}-inherit`, "Use the library's", (cx) => set("inherit", cx), { variant: "ghost", disabled: !v.manages }),
    toggle(`${id}-on`, resolution.on, (on, cx) => set(on ? "on" : "off", cx), !v.manages || FIXED.includes(resolution.source)),
  ];
}

/** What decided it, and why when that is not simply a choice. */
export const why = (now, tool) => {
  const resolution = now.tool(tool)?.resolution;
  return resolution ? facts((now.project > 0 || FIXED.includes(resolution.source)) && SOURCES[resolution.source], FIXED.includes(resolution.source) && resolution.reason, RUNTIME[resolution.runtime]) : "";
};

/** The harness in a tool's id, when it is one harness's: `prompt:pi:go`. */
const harnessesOf = (id) => id.split(":").filter((part) => HARNESSES[part]);

/** A `pi_ext_*` setting's extension in the catalog. Its one switch is the setting's, so it is not among the others. */
const extensionId = (name) => `extension:${name.replaceAll("_", "-")}`;
const BUILT_IN = EXTENSIONS.map(extensionId);

/** What `keep` leaves of a list, each with the number it has in the whole: the ids of its controls are made of that. */
const numbered = (list, keep) => (list ?? []).map((one, i) => [one, i]).filter(([one]) => keep(one));

/** The catalog's own tools of a kind: what is in no list of the core's settings. */
function library(v, now, kind, title, hint, ...more) {
  const found = numbered(now.catalog?.tools, ({ name, origin, local, resolution }) => resolution.kind === kind && !BUILT_IN.includes(resolution.id) && keeps(now, { name, path: origin, tool: resolution.id, local, harnesses: harnessesOf(resolution.id) }));
  if (found.length === 0 && !more.some(Boolean)) return [];
  return group(
    title,
    hint,
    paged(v, kind, found, ([{ name, owner, origin, local, resolution }, i]) => [
      row(
        `${kind}-${i}`,
        name,
        facts(owner, origin, why(now, resolution.id)),
        beside(
          local && pill(["neutral", "Project only"]),
          kind === "prompts" && origin?.startsWith("/") && button(`${kind}-${i}-open`, "Open", (cx) => openFile(v, cx, origin), { variant: "ghost" }),
          projectsButton(v, now, `${kind}-${i}`, resolution.id),
          activation(v, now, `${kind}-${i}`, resolution.id),
        ),
      ),
      traced(v, resolution.id),
    ]),
    more,
  );
}

// ---- skills ----

const askSkill = (v, cx) => {
  const here = v.scoped ?? v.projectOf(v.planTarget.id);
  v.ask(cx, {
    title: "New skill",
    description: "A skill is a set of steps an agent reads when it needs them. It wants two numbered steps or more, and a section on Error Recovery.",
    submit: "Add skill",
    fields: [
      { key: "name", label: "Name", hint: "Lower-case letters, digits, - and _." },
      { key: "description", label: "When to use it" },
      ...projectFields(v, v.scoped?.cwd ? [v.scoped.cwd] : []),
      { key: "body", label: "Steps", kind: "area", value: "1. \n2. \n\n## Error Recovery\n" },
    ],
    run: ({ name, description, body, ...values }) => {
      const projects = projectsIn(values, here?.cwd);
      return { type: "skill_write", op: "add", name, description, body, ...(projects.length > 0 && { scope_projects: projects.join(",") }) };
    },
  });
};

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

/** The harnesses something is for: ticking none is not an answer, as an empty list is all of them. */
const harnessFields = (harnesses = []) => [
  { key: "every", label: "Agents", kind: /** @type {const} */ ("choice"), value: harnesses.length > 0 ? "some" : "all", options: [["all", "Every agent"], ["some", "Only some…"]] },
  { key: "harnesses", label: "Which agents", kind: /** @type {const} */ ("many"), value: harnesses.join("\n"), options: Object.entries(HARNESSES).map(([id, { name }]) => [id, name]), when: ({ every }) => every === "some" },
];
const harnessesIn = ({ every, harnesses }) => (every === "all" ? [] : harnesses.split("\n").filter(Boolean));

const shareSkill = (v, cx, skill) =>
  v.load(cx, { type: "skill_list", edit_path: skill.path }, ({ edit }, cx) => {
    const here = v.scoped ?? v.projectOf(v.planTarget.id);
    v.ask(cx, {
      title: `Who gets ${skill.name}`,
      description: edit.scope_invalid ? "Its rules cannot be read. Saving replaces them all." : "Written in the skill's own file. Where it does not apply, it cannot be turned on.",
      submit: "Save",
      fields: [...harnessFields(edit.harnesses), ...projectFields(v, edit.projects)],
      run: (values) => ({
        type: "skill_set_scope", name: skill.name, harnesses: harnessesIn(values).join(","), projects: projectsIn(values, here?.cwd).join(","),
        expected_version: edit.version, expected_path: edit.path, expected_hash: edit.hash,
      }),
    });
  });

/** A name for a copy, when there is one of its own name already. */
const another = (slug) => `${slug.slice(0, 55)}-imported`;

/** Copies a harness's own skill in: the core first says what it would copy, and is then held to that. */
const adoptSkill = (v, cx, skill) =>
  v.load(cx, { type: "skill_adopt", source_path: skill.path }, (found, cx) => {
    const here = v.scoped ?? v.projectOf(v.planTarget.id);
    const slug = found.slug ?? "";
    const taken = found.conflict === true || (v.s.skills ?? []).some((one) => one.source !== "native" && one.name === slug);
    v.ask(cx, {
      title: `Copy ${skill.name} into Deckhand`,
      description: `Deckhand manages the copy and shares it with every agent. ${plural(found.file_count ?? 0, "more file")} ${found.file_count === 1 ? "goes" : "go"} with it.${taken ? ` There is a skill ${slug} already, so this one needs another name.` : ""}`,
      submit: "Copy skill",
      fields: [
        { key: "name", label: "Name", value: taken ? another(slug) : slug },
        ...projectFields(v, v.scoped?.cwd ? [v.scoped.cwd] : []),
        ...(found.can_archive ? [{ key: "original", label: "The original", kind: /** @type {const} */ ("choice"), value: "archive", options: [["archive", "Archive it (recommended)"], ["keep", "Leave it there"]] }] : []),
      ],
      check: ({ name }) => (taken && name === slug ? "That name is taken: give another." : ""),
      run: ({ name, original, ...values }) => ({
        type: "skill_adopt", source_path: skill.path, name, projects: projectsIn(values, here?.cwd).join(","), expected_digest: found.digest, archive_source: original === "archive", cleanup_symlinks: original === "archive",
      }),
    });
  });

/**
 * Has a skill checked for a project's folder, "" for none. The answer is of that project: it is dropped when another
 * is chosen by then, or another check was asked for.
 */
function verify(v, cx, skill, root, more = {}) {
  const own = (v.verifyGen += 1);
  v.do(cx, { type: "skill_verify", name: skill.name, ...(root && { project_root: root }), ...more }, (data, cx) => {
    if (own === v.verifyGen && root === (v.scoped?.cwd ?? "")) v.set(cx, { verified: { ...data, name: skill.name, root } });
  });
}

/** What the last check said, for the skill and the project it was of. */
function verified(v, now, id, skill) {
  const found = v.verified;
  const root = now.scoped?.cwd ?? "";
  if (found?.name !== skill.name || (found.root ?? "") !== root) return [];
  const checks = (found.checks ?? []).map((words) => words.join(" "));
  const absent = found.commands_missing ?? [];
  return [
    note(facts(found.lint_ok ? "It is well formed" : "It is not well formed", titled(found.status), absent.length > 0 && `Commands that are not here: ${absent.join(", ")}`), found.lint_ok ? "muted" : "danger"),
    checks.length > 0 && note(`Its checks: ${checks.join("; ")}`),
    checks.length > 0 && !root && note("Choose a project above to run them in a copy of it."),
    checks.length > 0 && root && [note(`They run as you, in a copy of ${root}, and can reach your files and the network.`, "warning"), line(button(`${id}-run`, "Run the checks", (cx) => verify(v, cx, skill, root, { run_checks: true, confirm_digest: found.checks_digest })))],
  ];
}

function skillRows(v, now, skill, i) {
  const native = skill.source === "native";
  const id = `skill-${i}`;
  const open = v.unfolded === id;
  const archived = skill.status === "archived";
  const at = { name: skill.name, expected_version: skill.version };
  const send = (request) => (cx) => v.do(cx, request);
  /** A native skill that is off is hidden by one of Deckhand's with its name: it is listed so that this can be seen. */
  const hidden = native && skill.enabled === false;
  const quiet = /** @type {const} */ ({ variant: "ghost" });
  const actions = () => native
    ? [
        button(`${id}-adopt`, hidden ? "Copy under another name…" : "Copy into Deckhand…", (cx) => adoptSkill(v, cx, skill)),
        button(`${id}-remove`, "Remove…", (cx) => v.confirm(cx, { title: `Remove ${skill.name}?`, message: `${harnessName(skill.harness)} no longer has it. A copy is kept, to restore it from.`, label: "Remove", command: { type: "skill_remove", kind: "native", source_path: skill.path } }), quiet),
      ]
    : [
        !archived && [button(`${id}-edit`, "Edit…", (cx) => editSkill(v, cx, skill)), button(`${id}-share`, "Who gets it…", (cx) => shareSkill(v, cx, skill))],
        skill.enabled || archived
          ? archived
            ? button(`${id}-archive`, "Restore", send({ type: "skill_write", op: "unarchive", ...at }))
            : button(`${id}-archive`, "Archive…", (cx) => v.confirm(cx, { title: `Archive ${skill.name}?`, message: "No agent gets it any more. It stays in the list, and you can restore it.", label: "Archive", command: { type: "skill_write", op: "archive", ...at } }))
          : button(`${id}-activate`, "Activate", send({ type: "skill_graduate", ...at })),
        !archived && button(`${id}-lock`, skill.locked ? "Unlock" : "Lock", send({ type: "skill_write", op: "update", ...at, ...(skill.locked ? { unlock: true } : { locked: true }) }), quiet),
        !skill.trusted && button(`${id}-trust`, "Trust its files", send({ type: "skill_trust_assets", name: skill.name })),
        button(`${id}-verify`, "Check it", (cx) => verify(v, cx, skill, now.scoped?.cwd ?? ""), quiet),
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
  const state = native ? ["neutral", hidden ? "Deckhand's is used" : harnessName(skill.harness)] : archived ? ["neutral", "Archived"] : skill.scope_invalid ? ["danger", "Unreadable rules"] : skill.enabled ? ["success", "Active"] : ["info", "Draft"];
  return [
    row(
      id,
      skill.name,
      facts(skill.description, native && harnessName(skill.harness), !native && why(now, `skill:${skill.name}`)),
      beside(!native && !skill.trusted && pill(["warning", "Files changed"]), pill(state), button(`${id}-more`, open ? "Less" : "More", (cx) => v.unfold(id, cx), quiet), !native && !archived && activation(v, now, id, `skill:${skill.name}`)),
    ),
    open &&
      wide(
        note(facts(skill.path, skill.version > 0 && `Version ${skill.version}`, skill.locked && "Locked", !native && `Agents: ${skill.harness || "all"}`, skill.projects?.length > 0 && `Projects: ${joined(skill.projects)}`)),
        line(v.manages && actions(), !native && projectsButton(v, now, id, `skill:${skill.name}`)),
        !native && traced(v, `skill:${skill.name}`),
        verified(v, now, id, skill),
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
      { key: "scope", label: "For", kind: "choice", value: project ? "project" : "global", options: [["global", "Every project"], ...(project ? [["project", `Only ${v.scoped?.name}`]] : [])] },
    ],
    run: ({ name, harness, scope }) => ({ type: "prompt_create", name, harness, scope, ...(scope === "project" && { project_id: project }) }),
    then: ({ path }, cx) => path && openFile(v, cx, path),
  });
};

/** How many of what was removed are shown at a time. */
const REMOVED_PAGE = 20;

/** What was removed and can come back: one row, until it is opened. */
const removed = (v) => {
  const backups = (v.backups?.adoptions ?? []).filter(({ kind, restored }) => !restored && (kind === "skill_removed" || kind === "native_skill_removed"));
  if (backups.length === 0) return [];
  const open = v.unfolded === "removed";
  return group(
    "Removed",
    "",
    row("removed", `Removed backups (${backups.length})`, "Copies of what was removed, to restore it from.", button("removed-more", open ? "Hide" : "Show", (cx) => v.unfold("removed", cx), { variant: "ghost" })),
    open && paged(v, "removed", backups, ({ id, source_path }, i) =>
      row(
        `removed-${i}`,
        source_path.split("/").pop(),
        source_path,
        beside(
          button(`removed-${i}-restore`, "Restore", (cx) => v.do(cx, { type: "adoption_restore", id })),
          button(`removed-${i}-purge`, "Delete for good…", (cx) => v.confirm(cx, { title: "Delete this copy for good?", message: `${source_path} can then not come back.`, label: "Delete", command: { type: "adoption_purge", id } }), { variant: "ghost" }),
        ),
      ), REMOVED_PAGE),
  );
};

function skills(v, now) {
  /** Deckhand's and the agents' own, each with its number in the list of both. @type {[any, number][][]} */
  const [mine, found] = [[], []];
  let changed = 0;
  (v.s.skills ?? []).forEach((skill, i) => {
    const native = skill.source === "native";
    const archived = skill.status === "archived";
    const review = !native && !archived && !skill.trusted;
    if (review) changed += 1;
    const kept = keeps(now, {
      name: skill.name, path: skill.path, projects: skill.projects, harnesses: (skill.harness || "").split(",").filter(Boolean), tool: native ? "" : `skill:${skill.name}`,
      archived, review, local: skill.projects?.length > 0, native,
    });
    if (kept) (native ? found : mine).push([skill, i]);
  });
  const drawn = ([skill, i]) => skillRows(v, now, skill, i);
  return [
    comparison(v, now, ["skills", "prompts"]),
    group(
      "Shared skills",
      "One copy, for every agent.",
      mine.length === 0 && none(now, "No skills yet."),
      paged(v, "skills", mine, drawn),
      v.manages && changed > 0 && row("skills-changed", "Changed files", `${plural(changed, "skill")} with files you have not trusted yet.`, button("skills-trust-all", "Trust all…", (cx) => trustSkills(v, cx, changed))),
      spot("skills", spot("skill-new", v.manages ? row("skill-add-row", "New skill", now.scoped ? `For ${now.scoped.name}, unless you say otherwise.` : "", button("skill-add", "Write a skill…", (cx) => askSkill(v, cx))) : said("Skills are written at the Mac that Deckhand runs on."))),
    ),
    found.length > 0 && group("In the agents' own folders", "Copy one into Deckhand to share it.", paged(v, "native-skills", found, drawn), v.manages && row("skills-all", "All of them", "", button("skills-adopt-all", "Copy all…", (cx) => adoptSkills(v, cx)))),
    v.manages && removed(v),
    library(v, now, "prompts", "Prompts", "What you can start with a word in an agent.", spot("prompt-new", v.manages ? row("prompt-add-row", "New prompt", "", button("prompt-add", "Write a prompt…", (cx) => askPrompt(v, cx))) : said("Prompts are written at the Mac that Deckhand runs on."))),
  ];
}

// ---- what the harnesses keep themselves ----

/** How each harness is told of a server. */
const MCP = {
  claude: ["claude mcp add --scope user <name> -- <command>", "claude mcp remove --scope user <name>"],
  codex: ["codex mcp add <name> -- <command>", "codex mcp remove <name>"],
};

function mcp(v, now) {
  const servers = v.s.mcp_servers ?? [];
  const by = Object.keys(HARNESSES).filter((id) => MCP[id] || servers.some((server) => server.harness === id));
  const kept = numbered(servers, ({ name, origin, harness }) => keeps(now, { name, path: origin, harnesses: [harness], tool: `mcp:${harness}:${name}` }));
  return [comparison(v, now, ["mcp"]), by.map((harness) => {
    const own = kept.filter(([server]) => server.harness === harness);
    return group(
      `${harnessName(harness)}'s MCP servers`,
      `Kept in ${harnessName(harness)}'s own settings, which only it changes.`,
      own.length === 0 && none(now, "None."),
      paged(v, `mcp-${harness}`, own, ([{ name, account, origin, transport }, i]) =>
        row(`mcp-${i}`, name, facts(account, origin), beside(pill(["neutral", transport || "Server"]), origin?.startsWith("/") && button(`mcp-${i}-open`, "Open its file", (cx) => openFile(v, cx, origin), { variant: "ghost" }))),
      ),
      MCP[harness] &&
        spot(harness === "claude" && "claude_mcp", row(
          `mcp-${harness}-how`,
          "Add or remove one",
          "In a terminal. Fill in the name and the command.",
          beside(MCP[harness].map((command, i) => button(`mcp-${harness}-${i ? "remove" : "add"}`, i ? "Copy remove command" : "Copy add command", (cx) => cx.write_to_clipboard(command), { variant: "ghost" }))),
        )),
    );
  })];
}

/**
 * One of Deckhand's extensions for pi. It has the one switch, of the setting: for every project. A project that
 * has it otherwise says so, with the way back.
 */
function extension(v, now, name) {
  const id = extensionId(name);
  const own = now.project > 0 && now.tool(id)?.resolution;
  const otherwise = own && own.workspace !== "inherit";
  const key = `pi_ext_${name}`;
  const back = otherwise && button(`${key}-inherit`, "Use the library's", (cx) => v.do(cx, { type: "catalog_set_activations", changes: [`${now.project}/${id}=inherit`] }), { variant: "ghost", disabled: !v.manages });
  return setting(v, key, { disabled: !v.manages, source: otherwise ? `${own.on ? "On" : "Off"} in ${now.scoped?.name}: ${(SOURCES[own.source] ?? "set there").toLowerCase()}` : "", beside: back });
}

function plugins(v, now) {
  const all = numbered(v.s.plugins, ({ name, harness }) => keeps(now, { name, harnesses: [harness] }));
  return [
    comparison(v, now, ["extensions"]),
    group("Deckhand's extensions for pi", "Loaded with every pi tab. The switch is for every project.", EXTENSIONS.map((name) => extension(v, now, name))),
    library(v, now, "extensions", "Other extensions", ""),
    group(
      "Plugins",
      "Kept by the agent they belong to: /plugin in Claude Code, and Codex's own settings.",
      all.length === 0 && spot("claude_plugins", spot("codex_plugins", none(now, "None installed."))),
      paged(v, "plugins", all, ([plugin, i], at) => {
        const one = row(`plugin-${i}`, plugin.name, facts(harnessName(plugin.harness), plugin.account), pill(plugin.enabled ? ["success", "On"] : ["neutral", "Off"]));
        return at === 0 ? spot("claude_plugins", spot("codex_plugins", one)) : one;
      }),
    ),
  ];
}

// ---- subagents ----

/** Where a profile is, as every command about it takes it. */
const at = (profile) => ({ role: profile.role || profile.id, scope: profile.scope, project_cwd: profile.project_cwd ?? "" });

/** For whom a subagent is made or copied: every project, or the one chosen above. That is fixed when it is asked, and it has to be there still when it is sent. */
function placement(v) {
  const project = v.scoped;
  return {
    field: { key: "scope", label: "For", kind: /** @type {const} */ ("choice"), value: project?.cwd ? "project" : "global", options: [["global", "Every project"], ...(project?.cwd ? [["project", `Only ${project.name}`]] : [])], hint: project ? "" : "Choose a project in the Tool Library to make one only for it." },
    placed: (scope) => (scope === "project" ? { scope, project_cwd: project?.cwd } : { scope: "global" }),
    /** Sends nothing once the project is gone. */
    held: (scope, request) => {
      if (scope !== "project" || isThere(v, project)) return request;
      toast("That project is gone: choose where it goes again", "warning");
      return [];
    },
  };
}

const askProfile = (v, cx, template = "blank") => {
  const { field, placed, held } = placement(v);
  v.ask(cx, {
    title: "New subagent",
    submit: "Create",
    fields: [
      { key: "slug", label: "Name", hint: "Lower-case letters, digits and -." },
      { key: "description", label: "What it is for", optional: true },
      { key: "template", label: "Start from", kind: "choice", value: template, options: [["blank", "Nothing"], ...(v.s.subagent_templates ?? []).filter(({ id }) => id !== "blank").map(({ id, title }) => [id, title])] },
      field,
    ],
    run: ({ slug, description, template, scope }) => held(scope, { type: "subagent_profile_create", slug, template, ...placed(scope), ...(description && { description }) }),
  });
};

/** The rules of a profile's file, and of what kind each is. */
const RULES = { description: "", model: "", mode: "", thinking: "", fallback_models: [], harnesses: [], projects: [], tools: [], exclude_tools: [], skills: [], mcp_servers: [] };

const crossing = (edit) => (edit.cross_provider ? "yes" : "no");

/** What is sent for a profile that was edited: the prompt under the rules it had, and only the rules that changed. */
export function profileChange(edit, values) {
  const changed = Object.entries(RULES).filter(([key, kind]) => values[key] !== undefined && values[key] !== (Array.isArray(kind) ? joined(edit[key]) : (edit[key] ?? "")));
  // the core takes a list without entries as no change: a blank one empties it
  const rules = changed.map(([key, kind]) => [key, Array.isArray(kind) ? (listed(values[key]).length > 0 ? listed(values[key]) : [""]) : values[key]]);
  return { type: /** @type {const} */ ("subagent_profile_set"), ...at(edit), text: `${edit.frontmatter ?? ""}${values.text}`, expected_hash: edit.hash, expected_path: edit.path, ...Object.fromEntries(rules), ...(values.cross_provider !== undefined && values.cross_provider !== crossing(edit) && { cross_provider: values.cross_provider === "yes" }) };
}

/** Models a subagent can be given: those pi knows, and the one it has. */
const modelsOf = (v, model) => [["", "The one of the session that starts it"], ...[...new Set([...(v.s.choices?.models ?? []).map(({ id }) => id), model])].filter(Boolean).map((id) => [id, id])];

/** Opens a profile as its file is now, and saves it only over that. */
const editProfile = (v, cx, profile) =>
  v.load(cx, { type: "subagent_profiles_get", edit_path: profile.path }, ({ edit }, cx) => {
    const thinking = [...new Set(["", ...THINKING, edit.thinking ?? ""])];
    const here = v.scoped ?? v.projectOf(v.planTarget.id);
    const shared = edit.scope !== "project"; // one that a project keeps is that project's alone
    v.ask(cx, {
      title: `Edit ${profile.name}`,
      submit: "Save",
      fields: [
        { key: "description", label: "What it is for", value: edit.description ?? "", optional: true },
        { key: "text", label: "Prompt", kind: "area", value: edit.text },
        { key: "mode", label: "It may", kind: "choice", value: edit.mode ?? "", options: [["", "What its agent allows"], ["writer", "Write files"], ["read-only", "Only read"]], optional: true },
        { key: "model", label: "Model", hint: "Empty is the one of the session that starts it.", value: edit.model ?? "", optional: true },
        { key: "fallback_models", label: "When that model cannot be had", hint: "Other models to try, in this order, with commas between.", value: joined(edit.fallback_models), optional: true },
        { key: "thinking", label: "Thinking", kind: "choice", value: edit.thinking ?? "", options: thinking.map((level) => [level, titled(level) || "The model's own"]), optional: true },
        { key: "cross_provider", label: "Another provider's model", kind: "choice", value: crossing(edit), options: [["no", "Only the provider of the session that starts it"], ["yes", "Prefer another provider, for a second opinion"]] },
        ...harnessFields(edit.harnesses),
        ...(shared ? projectFields(v, edit.projects) : []),
        { key: "tools", label: "Tools", hint: "With commas between. Empty is all of them.", value: joined(edit.tools), optional: true },
        { key: "exclude_tools", label: "Never these tools", value: joined(edit.exclude_tools), optional: true },
        { key: "skills", label: "Skills", value: joined(edit.skills), optional: true },
        { key: "mcp_servers", label: "MCP servers", value: joined(edit.mcp_servers), optional: true },
      ],
      run: (values) => profileChange(edit, { ...values, harnesses: joined(harnessesIn(values)), projects: shared ? joined(projectsIn(values, here?.cwd)) : undefined }),
    });
  });

/** Changes only a profile's model. */
const askProfileModel = (v, cx, profile) =>
  v.load(cx, { type: "subagent_profiles_get", edit_path: profile.path }, ({ edit }, cx) =>
    v.ask(cx, {
      title: `${profile.name}'s model`,
      submit: "Save",
      fields: [{ key: "model", label: "Model", kind: "choice", value: edit.model ?? "", options: modelsOf(v, edit.model), optional: true }],
      run: ({ model }) => ({ type: "subagent_profile_set", ...at(edit), model, expected_hash: edit.hash, expected_path: edit.path }),
    }),
  );

const cloneProfile = (v, cx, profile) => {
  const { role, scope, project_cwd } = at(profile);
  const { field, placed, held } = placement(v);
  v.ask(cx, {
    title: `Copy ${profile.name}`,
    submit: "Copy",
    fields: [{ key: "slug", label: "Name of the copy", hint: "Lower-case letters, digits and -." }, field],
    run: (values) => held(values.scope, { type: "subagent_profile_clone", source_role: role, source_scope: scope, source_project_cwd: project_cwd, target_slug: values.slug, ...placed(values.scope) }),
  });
};

/** A native subagent's name as one of Deckhand's. */
const slugOf = (native) => (native.path ?? native.name).split("/").pop().replace(/\.(md|toml)$/, "").toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-+|-+$/g, "") || "imported";

const adoptProfile = (v, cx, native) => {
  const { field, placed, held } = placement(v);
  const slug = native ? slugOf(native) : "";
  const taken = native && (native.already_in_deckhand || (v.s.subagent_profiles ?? []).some((profile) => profile.id === slug));
  v.ask(cx, {
    title: native ? `Copy ${native.name} into Deckhand` : "Copy every subagent into Deckhand",
    description: !native ? "The ones in the agents' own folders. Those Deckhand has already are left out." : taken ? "Deckhand has one of that name already. Give this one another name to keep both." : "Deckhand manages the copy and shares it with every agent.",
    submit: "Copy",
    fields: [
      ...(native ? [{ key: "slug", label: "Name", hint: "Lower-case letters, digits and -.", value: taken ? another(slug) : slug }] : []),
      field,
      { key: "original", label: "The original", kind: "choice", value: native && !native.can_archive ? "keep" : "archive", options: [...(native && !native.can_archive ? [] : [["archive", "Archive it (recommended)"]]), ["keep", "Leave it there"]] },
    ],
    check: ({ slug: name }) => (taken && name === slug ? "That name is taken: give another." : ""),
    run: ({ slug: name, scope, original }) => {
      const how = { ...placed(scope), archive_native: original === "archive" };
      return held(scope, native ? { type: "subagent_adopt", source_path: native.path, ...(name !== slug && { slug: name }), ...how } : { type: "subagents_adopt_all", ...how });
    },
  });
};

function profileRows(v, now, profile, i) {
  const id = `profile-${i}`;
  const open = v.unfolded === id;
  const own = at(profile);
  const tool = profile.scope === "project" ? `profile:project:${profile.id}` : `subagent:${profile.id}`;
  const quiet = /** @type {const} */ ({ variant: "ghost" });
  const actions = () => profile.archived
    ? [
        button(`${id}-restore`, "Restore", (cx) => v.do(cx, { type: "subagent_profile_archive", ...own, archived: false })),
        button(`${id}-purge`, "Delete for good…", (cx) => v.confirm(cx, { title: `Delete ${profile.name} for good?`, message: "This cannot be undone.", label: "Delete", command: { type: "subagent_profile_purge", ...own } }), quiet),
      ]
    : [
        profile.path && [button(`${id}-edit`, "Edit…", (cx) => editProfile(v, cx, profile)), button(`${id}-model`, "Change model…", (cx) => askProfileModel(v, cx, profile))],
        button(`${id}-clone`, "Copy…", (cx) => cloneProfile(v, cx, profile)),
        profile.builtin && profile.customized && button(`${id}-reset`, "Reset…", (cx) => v.confirm(cx, { title: `Reset ${profile.name}?`, message: "Your prompt and rules are replaced by the ones it came with.", label: "Reset", command: { type: "subagent_profile_set", ...own, reset: true, expected_hash: profile.hash, expected_path: profile.path } }), quiet),
        !profile.builtin && button(`${id}-archive`, "Archive…", (cx) => v.confirm(cx, { title: `Archive ${profile.name}?`, message: "No agent can use it any more. It stays in the list, and you can restore it.", label: "Archive", command: { type: "subagent_profile_archive", ...own, archived: true, ...(profile.hash && { expected_hash: profile.hash }) } }), quiet),
      ];
  return [
    row(
      id,
      profile.name,
      facts(profile.description, profile.model && `Model: ${profile.model}`, why(now, tool)),
      beside(
        profile.pi_native_wins && pill(["warning", "pi uses its own"]),
        pill(["neutral", profile.archived ? "Archived" : profile.scope === "project" ? "Project" : profile.builtin ? (profile.customized ? "Changed" : "Built in") : "Yours"]),
        button(`${id}-more`, open ? "Less" : "More", (cx) => v.unfold(id, cx), quiet),
        !profile.archived && activation(v, now, id, tool),
      ),
    ),
    open &&
      wide(
        note(facts(profile.path, profile.mode && titled(profile.mode), profile.model && `Model: ${profile.model}`, profile.thinking && `Thinking: ${profile.thinking}`, profile.projects?.length > 0 && `Projects: ${joined(profile.projects)}`, profile.estimated_tokens > 0 && `About ${profile.estimated_tokens} tokens`)),
        line((profile.harnesses?.length > 0 ? profile.harnesses : Object.keys(HARNESSES)).map((harness) => pill(["neutral", harnessName(harness)]))),
        line(v.manages && actions(), projectsButton(v, now, id, tool)),
        traced(v, tool),
      ),
  ];
}

function subagents(v, now) {
  const { scoped } = now;
  // the core lists what a project keeps itself only for the one on screen, so it is shown where that one is chosen, and in the library
  const profiles = numbered(
    v.s.subagent_profiles,
    (profile) =>
      (profile.scope !== "project" || !scoped || profile.project_cwd === scoped.cwd) &&
      keeps(now, {
        name: `${profile.name} ${profile.id}`, path: profile.path, projects: profile.projects?.length > 0 ? profile.projects : [profile.project_cwd].filter(Boolean), harnesses: profile.harnesses,
        tool: profile.scope === "project" ? `profile:project:${profile.id}` : `subagent:${profile.id}`, archived: profile.archived, local: profile.scope === "project" || profile.projects?.length > 0, review: profile.pi_native_wins === true,
      }),
  );
  const natives = numbered(v.s.subagent_native, (native) => keeps(now, { name: native.name, path: native.path, harnesses: [native.harness], projects: [native.project_cwd].filter(Boolean), native: true, local: native.scope === "project" }));
  const elsewhere = scoped && scoped.id !== v.planTarget.id;
  const templates = (v.s.subagent_templates ?? []).filter(({ id }) => id !== "blank");
  return [
    comparison(v, now, ["subagents"]),
    group(
      "Subagents",
      "The roles an agent can hand work to.",
      profiles.length === 0 && none(now, "None yet."),
      paged(v, "profiles", profiles, ([profile, i]) => profileRows(v, now, profile, i)),
      elsewhere && said(`What ${scoped.name} keeps in its own folder is listed while a session of it is on screen.`),
      spot("crew", spot("profile-new", v.manages ? row("profile-add-row", "New subagent", scoped ? `For ${scoped.name}, unless you say otherwise.` : "", button("profile-add", "Create…", (cx) => askProfile(v, cx))) : said("Subagents are made at the Mac that Deckhand runs on."))),
    ),
    v.manages && templates.length > 0 && group("Templates", "A prompt and rules to start from.", templates.map(({ id, title, description }) => row(`template-${id}`, title, description, button(`template-${id}-use`, "Use…", (cx) => askProfile(v, cx, id), { variant: "ghost" })))),
    natives.length > 0 &&
      group(
        "In the agents' own folders",
        "Copy one into Deckhand to share it.",
        paged(v, "natives", natives, ([native, i]) =>
          row(
            `native-${i}`,
            native.name,
            facts(harnessName(native.harness), native.path),
            beside(native.already_in_deckhand && pill(["neutral", "Name is taken"]), button(`native-${i}-adopt`, native.already_in_deckhand ? "Copy under another name…" : "Copy into Deckhand…", (cx) => adoptProfile(v, cx, native), { disabled: !v.manages })),
          ),
        ),
        v.manages && natives.some(([native]) => !native.already_in_deckhand) && row("native-all", "All of them", "", button("native-adopt-all", "Copy all…", (cx) => adoptProfile(v, cx))),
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

/** The bar over the lists: which project they are of, what they are cut down to, and what goes for all the tools there. */
function bar(v, now) {
  const { project, catalog } = now;
  const managed = project ? catalog?.managed_only_here : catalog?.managed_only_default ? "on" : "off";
  const policy = (cx, managed_only) => v.do(cx, { type: "catalog_set_policy", project_id: project, managed_only });
  const lists = v.tab < 4; // the setups are no tools: nothing sifts or compares them
  return group(
    "",
    "",
    wide(line(Text.new("Show for").size("sm").ink("muted"), Select.new(v.scope).label("Show the tools for").w(200).on_change((_, cx) => void v.turn(cx, {})), lists && filters(v))),
    wide(
      line(
        spot(
          "tools-policy",
          catalog?.error
            ? note(catalog.error, "danger")
            : Tooltip.new("Agents leave out the tools they find by themselves").child(toggle("tools-policy-on", catalog?.managed_only_effective, (on, cx) => policy(cx, on ? "on" : "off"), !v.manages).label("Only what Deckhand assigns")),
        ),
        !catalog?.error && project > 0 && managed !== "inherit" && button("tools-policy-inherit", "Use the library's", (cx) => policy(cx, "inherit"), { variant: "ghost", disabled: !v.manages }),
        Stack.new().flex_1(),
        lists && now.filtered && button("tools-clear", "Clear filters", (cx) => clear(v, cx), { variant: "ghost" }),
        lists &&
          spot(
            "tools-compare",
            button(
              "tools-compare-go",
              v.comparing ? "Stop comparing" : "Compare projects",
              (cx) => {
                if (v.comparing) return v.set(cx, { comparing: false, compared: null });
                v.compare();
                cx.notify();
              },
              { variant: v.comparing ? "subtle" : "ghost" },
            ),
          ),
      ),
    ),
    !v.manages && said("Tools can be changed only at the Mac that Deckhand runs on."),
  );
}

export function tools(v) {
  const now = reading(v);
  return [
    parts("tool-kinds", TABS.tools, v.tab, (tab, cx) => v.turn(cx, { tab })),
    v.tab !== 4 && bar(v, now), // mods are not a project's
    [skills, mcp, plugins, subagents, mods, setups][v.tab](v, now),
  ];
}
