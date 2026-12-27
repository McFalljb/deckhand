// Atlas & Jobs: who Atlas is, what is remembered, and what a job may cost.

import { InlineEditRow, Select } from "deckhand-ui";
import { run, toast } from "deckhand";
import { openOwn } from "./files.js";
import { LIMIT, LIMITS, TABS, readLimit } from "./model.js";
import { button, columns, dim, group, line, note, parts, row, said, spot, toggle, whole, wide } from "./parts.js";
import { setting } from "./switches.js";

/** @typedef {import("./main.js").default} Settings */
/** @typedef {import("gpui-kit").Context} Context */

const UNREAD = "Not read yet";

/** A value that is edited in place, by its `row`. What was not read, or cannot be sent, is only shown: an empty one would be saved over what there is. @param {Settings} v @param {import("../../lib/protocol.gen.js").CommandName} type @param {string} key @param {string} label @param {unknown} view @param {import("gpui-kit").Element} row */
const edit = (v, type, key, label, view, row) => (view && v.may(type) ? row : line(dim(label).flex_1().min_w_0(), dim(view ? v.edits[key].value() || "Not set" : UNREAD)));

/** Saves a limit that was edited, or says why it cannot be that. @param {Settings} v @param {Context} cx @param {string} id @param {string} text */
function saveLimit(v, cx, id, text) {
  if (!v.may("job.set_limits")) return;
  const [number, problem] = readLimit(id, text);
  if (problem) {
    toast(`${LIMITS[id][0]}: ${problem}`, "danger");
    v.edits[id].set_value(String(v.views.jobs?.limits[LIMIT[id]] ?? "")); // the row shows what was typed as if it were saved
  } else v.do(cx, { type: "job.set_limits", [LIMIT[id]]: number });
}

/** The pi that runs jobs: the core takes a whole path. @param {Settings} v @param {Context} cx @param {string} path */
function savePi(v, cx, path) {
  if (!v.may("job.set_pi_path")) return;
  if (path && !path.startsWith("/")) {
    toast("pi for jobs: the whole path is needed, from its first /.", "danger");
    v.edits.pi_path.set_value(v.views.settings?.job_pi ?? "");
  } else v.do(cx, { type: "job.set_pi_path", ...(path && { path }) });
}

/** What a job may cost, beside what else stops one. */
const COSTS = ["max_cost", "day", "week", "month"];

/** @param {Settings} v */
const limits = (v) => {
  const card = (/** @type {string} */ title, /** @type {string} */ about, /** @type {string[]} */ ids) =>
    group(title, about, ids.map((id) => wide(edit(v, "job.set_limits", id, LIMITS[id][0], v.views.jobs, InlineEditRow.new(v.edits[id]).on_save((text, cx) => void saveLimit(v, cx, id, text))), note(LIMITS[id][1]))));
  const others = Object.keys(LIMITS).filter((id) => !COSTS.includes(id));
  return whole(spot("job_limits", columns(320, card("Cost and budget", "For jobs that set none of their own. 0 is no limit.", COSTS), card("Time, turns and loops", "What stops a run, or keeps one from starting.", others))));
};

/** @param {Settings} v */
const jobs = (v) => [
  group(
    "Running",
    "",
    setting(v, "jobs_paused", { label: "Pause every job" }),
    spot("pi_path", wide(edit(v, "job.set_pi_path", "pi_path", "pi for jobs", v.views.settings, InlineEditRow.new(v.edits.pi_path).on_save((path, cx) => void savePi(v, cx, path.trim()))), note("The pi that runs jobs. Empty is the one your shell finds."))),
    spot("jobs", row("jobs-show", "Schedules, runs and costs", "", button("jobs-open", "Open Jobs", () => (v.leave(), run("show_jobs"))))),
  ),
  limits(v),
];

/** The projects whose memory is read together with a project's. @param {Settings} v @param {string} id */
export function memoryLinks(v, id) {
  const here = v.projectOf(v.planTarget.id);
  const links = v.views.settings?.memory_links;
  const linked = (/** @type {string} */ other) => links.some((link) => (link.project === here.id && link.other === other) || (link.other === here.id && link.project === other));
  const others = here && links ? v.localProjects().filter((project) => project.id !== here.id && (!project.hidden || linked(project.id))) : [];
  const about = !here ? "Open a session of a project to link its memory with others." : !links ? UNREAD : others.length > 0 ? `${here.name} also reads the memory of the projects turned on here, and they its own.` : "There is no other project here.";
  return group(
    here ? `Memory linked with ${here.name}` : "Linked memory",
    "Transcript search, recent sessions and notes are shared both ways. Account limits still apply.",
    spot(id, said(about)),
    others.map((project) => row(`memory-${project.id}`, project.name, "", toggle(`memory-${project.id}-linked`, linked(project.id), (linked, cx) => v.do(cx, { type: "memory.link_projects", project: here.id, other: project.id, linked }), !v.may("memory.link_projects")))),
  );
}

/** @param {Settings} v */
const memory = (v) => [
  group(
    "Memory",
    "",
    setting(v, "atlas_learns"),
    row("memory_fts_retention_days", "Keep what can be searched", "Of past sessions.", v.views.settings ? Select.new(v.selects.retention).label("Keep what can be searched").w(140).disabled(!v.may("memory.set_retention")).on_change((days, cx) => void v.do(cx, { type: "memory.set_retention", days: Number(days) })) : dim(UNREAD)),
  ),
  memoryLinks(v, "memory-links"),
];

/** @param {Settings} v */
function who(v) {
  const { atlas } = v.views;
  return group(
    "Identity and model",
    "Atlas is the agent that knows every project.",
    spot("agent_name", wide(edit(v, "atlas.set_name", "agent_name", "Atlas's name", atlas, InlineEditRow.new(v.edits.agent_name).on_save((name, cx) => { if (v.may("atlas.set_name")) void v.do(cx, { type: "atlas.set_name", name: name.trim() }); })))),
    row("atlas_model", "Model", "For Atlas and the jobs that name none.", atlas ? Select.new(v.selects.model).label("Atlas's model").w(260).disabled(!v.may("atlas.set_model")).on_change((model, cx) => void v.do(cx, { type: "atlas.set_model", ...(model && { model }), ...(atlas.thinking && { thinking: atlas.thinking }) })) : dim(UNREAD)),
    row("atlas-prompt", "Prompt", "ATLAS.md: what Atlas is told at each start.", button("atlas-prompt-edit", "Edit Atlas's prompt", () => openOwn(v, "agent_prompt"))),
  );
}

/** @param {Settings} v */
export const atlas = (v) => [parts("atlas-kinds", TABS.atlas, v.tab, (tab, cx) => v.turn(cx, { tab })), [who, memory, jobs][v.tab](v)];
