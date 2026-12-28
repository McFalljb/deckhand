// Atlas & Jobs: who Atlas is, what is remembered, and what a job may cost.

import { InlineEditRow, Select } from "deckhand-ui";
import { run, toast } from "deckhand";
import { openOwn } from "./files.js";
import { LIMITS, TABS, readLimit } from "./model.js";
import { button, columns, group, note, parts, row, said, spot, toggle, whole, wide } from "./parts.js";
import { setting } from "./switches.js";

/** Saves a limit that was edited, or says why it cannot be that. */
function saveLimit(v, cx, id, text) {
  const [number, problem] = readLimit(id, text);
  if (problem) {
    toast(`${LIMITS[id][0]}: ${problem}`, "danger");
    v.edits[id].set_value(String(v.s.job_limits?.[id] ?? "")); // the row shows what was typed as if it were saved
  } else v.do(cx, { type: "set_job_limits", [id]: number });
}

/** What a job may cost, beside what else stops one. */
const COSTS = ["max_cost", "day", "week", "month"];

const limits = (v) => {
  const card = (title, about, ids) => group(title, about, ids.map((id) => wide(InlineEditRow.new(v.edits[id]).on_save((text, cx) => void saveLimit(v, cx, id, text)), note(LIMITS[id][1]))));
  const others = Object.keys(LIMITS).filter((id) => !COSTS.includes(id));
  return whole(spot("job_limits", columns(320, card("Cost and budget", "For jobs that set none of their own. 0 is no limit.", COSTS), card("Time, turns and loops", "What stops a run, or keeps one from starting.", others))));
};

const jobs = (v) => [
  group(
    "Running",
    "",
    setting(v, "jobs_paused", { label: "Pause every job" }),
    spot("pi_path", wide(InlineEditRow.new(v.edits.pi_path).on_save((path, cx) => void v.do(cx, { type: "set_pi_path", path: path.trim() })), note("The pi that runs jobs. Empty is the one your shell finds."))),
    spot("jobs", row("jobs-show", "Schedules, runs and costs", "", button("jobs-open", "Open Jobs", () => (v.leave(), run("show_jobs"))))),
  ),
  limits(v),
];

/** The projects whose memory is read together with a project's: the core has them only for the one on screen. */
export function memoryLinks(v, id) {
  const { id: here, name } = v.planTarget;
  if (here !== v.current.id) return group(`Memory linked with ${name}`, "", spot(id, said(`Open a session of ${name} to link its memory with other projects.`)));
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

const memory = (v) => {
  const learns = v.s.safety?.atlas_learns ?? v.item("atlas_learns").value;
  return [
    group(
      "Memory",
      "",
      setting(v, "atlas_learns"),
      setting(v, "prompt_recall_enabled", { disabled: !learns, source: learns ? "" : "Turn on Agent memory to use prompt recall." }),
      row("memory_fts_retention_days", "Keep what can be searched", "Of past sessions.", Select.new(v.selects.retention).label("Keep what can be searched").w(140).on_change((days, cx) => void v.do(cx, { type: "set_memory_fts_retention", days: Number(days) }))),
    ),
    memoryLinks(v, "memory-links"),
  ];
};

const who = (v) => [
  group(
    "Identity and model",
    "Atlas is the agent that knows every project.",
    spot("agent_name", wide(InlineEditRow.new(v.edits.agent_name).on_save((name, cx) => void v.do(cx, { type: "set_agent_name", name: name.trim() })))),
    row("atlas_model", "Model", "For Atlas and the jobs that name none.", Select.new(v.selects.model).label("Atlas's model").w(260).on_change((model, cx) => void v.do(cx, { type: "set_agent_model", model }))),
    row("atlas-prompt", "Prompt", "ATLAS.md: what Atlas is told at each start.", button("atlas-prompt-edit", "Edit Atlas's prompt", () => openOwn(v, "agent_prompt"))),
  ),
];

export const atlas = (v) => [parts("atlas-kinds", TABS.atlas, v.tab, (tab, cx) => v.turn(cx, { tab })), [who, memory, jobs][v.tab](v)];
