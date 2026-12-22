// Atlas & Jobs: who Atlas is, what is remembered, and what a job may cost.

import { InlineEditRow, Select } from "deckhand-ui";
import { run, toast } from "deckhand";
import { openOwn } from "./files.js";
import { LIMITS, TABS, readLimit } from "./model.js";
import { button, group, note, parts, row, said, spot, toggle, wide } from "./parts.js";
import { setting } from "./switches.js";

/** Saves a limit that was edited, or says why it cannot be that. */
function saveLimit(v, cx, id, text) {
  const [number, problem] = readLimit(id, text);
  if (problem) {
    toast(`${LIMITS[id][0]}: ${problem}`, "danger");
    v.edits[id].set_value(String(v.s.job_limits?.[id] ?? "")); // the row shows what was typed as if it were saved
  } else v.do(cx, { type: "set_job_limits", [id]: number });
}

const limits = (v) =>
  group(
    "Job limits",
    "For the jobs that set none of their own. 0 is no limit.",
    Object.entries(LIMITS).map(([id, [, unit]], i) => {
      const one = wide(InlineEditRow.new(v.edits[id]).on_save((text, cx) => void saveLimit(v, cx, id, text)), note(unit));
      return i === 0 ? spot("job_limits", one) : one;
    }),
  );

const jobs = (v) => [
  group(
    "Jobs",
    "",
    setting(v, "jobs_paused", { label: "Pause every job" }),
    spot("jobs", row("jobs-show", "Schedules, runs and costs", "", button("jobs-open", "Open Jobs", () => (v.leave(), run("show_jobs"))))),
    spot("pi_path", wide(InlineEditRow.new(v.edits.pi_path).on_save((path, cx) => void v.do(cx, { type: "set_pi_path", path: path.trim() })), note("The pi that runs jobs. Empty is the one your shell finds."))),
  ),
  limits(v),
];

/** The projects whose memory is read together with a project's: the core has them only for the one on screen. */
export function memoryLinks(v, id) {
  const { id: here, name } = v.planTarget;
  const linked = v.s.memory_projects ?? [];
  return group(
    here > 0 ? `Memory linked with ${name}` : "Linked memory",
    "Transcript search, recent sessions and notes are shared both ways. Account limits still apply.",
    spot(id, said(here === 0 ? "Open a session of a project to link its memory with others." : linked.length > 0 ? `${name} also reads the memory of the projects turned on here, and they its own.` : "There is no other project here.")),
    here > 0 &&
      linked.map((project) =>
        row(`memory-${project.id}`, project.label, "", toggle(`memory-${project.id}-linked`, project.linked, (linked, cx) => (here === v.planTarget.id ? v.do(cx, { type: "set_project_memory_link", project_id: here, target_project_id: project.id, linked }) : toast("Another project is on screen now", "warning")))),
      ),
  );
}

const memory = (v) => [
  group(
    "Memory",
    "",
    setting(v, "atlas_learns"),
    setting(v, "prompt_recall_enabled"),
    row("memory_fts_retention_days", "Keep what can be searched", "Of past sessions.", Select.new(v.selects.retention).label("Keep what can be searched").w(140).on_change((days, cx) => void v.do(cx, { type: "set_memory_fts_retention", days: Number(days) }))),
  ),
  memoryLinks(v, "memory-links"),
];

const who = (v) => [
  group(
    "Atlas",
    "The agent that knows every project.",
    spot("agent_name", wide(InlineEditRow.new(v.edits.agent_name).on_save((name, cx) => void v.do(cx, { type: "set_agent_name", name: name.trim() })))),
    row("atlas_model", "Model", "For Atlas and the jobs that name none.", Select.new(v.selects.model).label("Atlas's model").w(260).on_change((model, cx) => void v.do(cx, { type: "set_agent_model", model }))),
    row("atlas-prompt", "Prompt", "ATLAS.md: what Atlas is told at each start.", button("atlas-prompt-edit", "Edit ATLAS.md", () => openOwn(v, "agent_prompt"))),
  ),
];

export const atlas = (v) => [parts("atlas-kinds", TABS.atlas, v.tab, (tab, cx) => v.turn(cx, { tab })), [who, memory, jobs][v.tab](v)];
