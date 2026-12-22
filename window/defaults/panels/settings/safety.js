// Safety, Confirmations & Limits: what agents may do by themselves, when Deckhand asks, what a job may
// cost, what is remembered, and the way back from a change.

import { InlineEditRow, Select } from "deckhand-ui";
import { run, toast } from "deckhand";
import { CALLERS, CLASSES, HARNESSES, LIMITS, facts, harnessName, plural, readLimit, titled, when } from "./model.js";
import { beside, button, group, note, pick, pill, row, said, toggle, wide } from "./parts.js";
import { setting } from "./switches.js";

const LEVELS = [["strict", "Strict"], ["balanced", "Balanced"], ["free", "Free"]];
const DIALS = [["mods", "Mods", "Scripts that add to Deckhand."], ["atlas_memory", "Memory", "What agents write down for later."], ["atlas_skills", "Skills", "What agents write in the library."]];
const MODES = [["ask", "Ask"], ["trusted", "Trusted"], ["auto", "Never ask"]];
const RULES = [["auto", "When it runs"], ["always", "Always"], ["never", "Never"]];
export const ACTIONS = {
  ui_layout: "Layout",
  theme: "Themes",
  keybinding: "Keys",
  mod_source: "Mods",
  mod_reload: "Reload mods",
  skill: "Skills",
  subagent: "Subagents",
  prompt: "Prompts",
  instruction: "Instructions",
  tool_setting: "Which tools are on",
};
const LASTS = { once: "Once", session: "Until Deckhand quits", until_revoked: "Until you revoke it" };

/**
 * One level for everything: the three dials, and the confirmations as they come with it. The core has the
 * command (`src/core/command_table.odin`), but `schema/released-v1.json`, which `deckhand.d.ts` is made from,
 * does not yet: the cast goes when W5-B cuts the schema again.
 * @returns {import("deckhand").Command}
 */
export const setLevel = (level) => /** @type {any} */ ({ type: "set_permission_level", level });

function permissions(v) {
  const safety = v.s.safety ?? {};
  const level = safety.permission_level ?? "balanced";
  return group(
    "Permission level",
    safety.permission_summary ?? "",
    row(
      "permission_level",
      "Everything",
      safety.dials_mixed ? "The three below differ." : "Memory, skills, mods and confirmations.",
      beside(safety.dials_mixed && button("permission-level-all", `Make all ${titled(level)}`, (cx) => v.do(cx, setLevel(level)), { variant: "ghost" }), pick("permission-level", LEVELS, level, (level, cx) => v.do(cx, setLevel(level)), { again: true })),
    ),
    DIALS.map(([area, label, hint]) => row(`dial-${area}`, label, hint, pick(`dial-${area}-level`, LEVELS, safety[`dial_${area}`] ?? "balanced", (level, cx) => v.do(cx, { type: "set_safety_dial", area, level })))),
    Object.keys(safety.permission_levels ?? {}).length > 0 && wide(LEVELS.map(([level, label]) => note(`${label}: ${safety.permission_levels[level]}`))),
    safety.trust_root_note && said(safety.trust_root_note),
  );
}

function confirmations(v) {
  const policy = v.s.confirm_policy ?? [];
  const caller = v.caller;
  const closing = v.s.close_confirm ?? [];
  const custom = v.s.safety?.confirm_overrides_count ?? 0;
  return [
    group(
      "When Deckhand asks you",
      "Before an agent or a script does one of these.",
      policy.length === 0 && said("Shown only at the Mac that Deckhand runs on."),
      policy.length > 0 && row("confirm-caller", "Asked by", custom > 0 ? `${plural(custom, "rule")} of your own.` : "As the permission level says.", pick("confirm-caller-pick", Object.entries(CALLERS), caller, (caller, cx) => v.set(cx, { caller }))),
      policy.filter((rule) => rule.caller === caller).map((rule) =>
        row(`confirm-${rule.class}`, CLASSES[rule.class] ?? titled(rule.class), "", pick(`confirm-${rule.class}-mode`, MODES, rule.mode, (mode, cx) => v.do(cx, { type: "set_confirm_policy", caller, class: rule.class, mode }))),
      ),
    ),
    closing.length > 0 &&
      group(
        "When you close a tab",
        "Whether Deckhand asks first.",
        closing.map(({ tab_kind, rule }) => row(`close-${tab_kind}`, titled(tab_kind), "", pick(`close-${tab_kind}-rule`, RULES, rule, (rule, cx) => v.do(cx, { type: "set_close_confirm", tab_kind, rule })))),
      ),
  ];
}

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
    setting(v, "jobs_paused", { label: "Pause every job" }),
    Object.entries(LIMITS).map(([id, [, unit]]) => wide(InlineEditRow.new(v.edits[id]).on_save((text, cx) => saveLimit(v, cx, id, text)), note(unit))),
    row("jobs-show", "Jobs", "Their schedules, runs and costs.", button("jobs-open", "Show jobs", () => (v.leave(), run("show_jobs")))),
  );

function memory(v) {
  const linked = v.s.memory_projects ?? [];
  const here = v.selected.value;
  return group(
    "Memory",
    "",
    setting(v, "atlas_learns"),
    setting(v, "prompt_recall_enabled"),
    row("memory_fts_retention_days", "Keep what can be searched", "Of past sessions.", Select.new(v.selects.retention).label("Keep what can be searched").w(140).on_change((days, cx) => v.do(cx, { type: "set_memory_fts_retention", days: Number(days) }))),
    here > 0 &&
      linked.map(({ id, label, linked }) =>
        row(`memory-${id}`, label, "Its memory is read in the project on screen too.", toggle(`memory-${id}-linked`, linked, (linked, cx) => v.do(cx, { type: "set_project_memory_link", project_id: here, target_project_id: id, linked }))),
      ),
  );
}

// ---- agent access ----

/** What a grant is for, which the core names `kind:id` (`grant_target_name` in `src/core/delegation.odin`). */
function goal(target, v) {
  const [, kind, id] = /^([^:]*):?(.*)$/s.exec(String(target ?? ""));
  const project = kind === "project" && v.localProjects().find((project) => String(project.id) === id);
  return project ? project.label || project.name : `${titled(kind)} ${id}`.trim() || "Not said";
}

function grantRow(v, grant, i) {
  const id = `grant-${i}`;
  const send = (request) => (cx) => v.do(cx, request);
  const live = grant.state === "active" || grant.state === "paused" || grant.state === "suspended_breaker";
  const open = v.unfolded === id;
  const agent = grant.agent ?? {};
  return [
    row(
      id,
      facts(harnessName(agent.harness), agent.profile),
      facts((grant.actions ?? []).map((action) => ACTIONS[action] ?? titled(action)).join(", "), (grant.targets ?? []).map((target) => goal(target, v)).join(", "), LASTS[grant.duration], grant.last_used_ts > 0 && `Used ${when(grant.last_used_ts)}`, grant.ended),
      beside(
        pill(grant.state === "active" ? ["success", "Active"] : grant.state === "suspended_breaker" ? ["warning", "Stopped: too many undone"] : ["neutral", titled(grant.state)]),
        live && [
          grant.actions?.length > 1 && button(`${id}-narrow`, open ? "Done" : "Narrow…", (cx) => v.unfold(id, cx), { variant: "ghost" }),
          grant.state === "active" ? button(`${id}-pause`, "Pause", send({ type: "grant_pause", id: grant.id }), { variant: "ghost" }) : button(`${id}-resume`, "Resume", send({ type: "grant_resume", id: grant.id }), { variant: "ghost" }),
          button(`${id}-revoke`, "Revoke", send({ type: "grant_revoke", id: grant.id }), { variant: "ghost" }),
        ],
      ),
    ),
    open && live && wide(note("Take one away. It cannot be given back to this grant."), grant.actions.map((action) => button(`${id}-less-${action}`, `Not ${ACTIONS[action] ?? titled(action)}`, send({ type: "grant_narrow", id: grant.id, actions: grant.actions.filter((own) => own !== action) }), { variant: "ghost" }))),
  ];
}

/** The switches of a new grant. */
function granting(v) {
  const now = v.granting;
  const project = v.localProjects().find(({ id }) => id === now.project) ?? v.localProjects()[0];
  const change = (cx, fields) => v.set(cx, { granting: { ...now, ...fields } });
  return group(
    "New grant",
    "The agent can change these in one project without asking, until you revoke it.",
    row("grant-agent", "Agent", "", pick("grant-agent-pick", Object.entries(HARNESSES).map(([id, { name }]) => [id, name]), now.harness, (harness, cx) => change(cx, { harness }))),
    row(
      "grant-project",
      "Project",
      project ? project.label || project.name : "Add a project first.",
      button("grant-project-next", "Another project", (cx) => change(cx, { project: v.localProjects()[(v.localProjects().indexOf(project) + 1) % v.localProjects().length].id }), { variant: "ghost", disabled: v.localProjects().length < 2 }),
    ),
    Object.entries(ACTIONS).map(([action, label]) => row(`grant-action-${action}`, label, "", toggle(`grant-action-${action}-on`, now.actions.includes(action), (on, cx) => change(cx, { actions: on ? [...now.actions, action] : now.actions.filter((own) => own !== action) })))),
    row(
      "grant-go",
      now.actions.length > 0 ? plural(now.actions.length, "kind of change", "kinds of change") : "Choose what it may change.",
      "",
      beside(
        button("grant-cancel", "Cancel", (cx) => v.set(cx, { granting: null }), { variant: "ghost" }),
        button(
          "grant-create",
          "Grant",
          (cx) =>
            v.do(cx, { type: "grant_create", harness: now.harness, profile: "default", actions: now.actions, targets: [`project:${project.id}`], duration: "until_revoked", created_from: "ui_action" }, (_, cx) => v.set(cx, { granting: null })),
          { disabled: now.actions.length === 0 || !project },
        ),
      ),
    ),
  );
}

function access(v) {
  const { grants = [], groups = [], propose_only: proposes = [], error } = v.access ?? {};
  return [
    group(
      "Agent access",
      "What an agent may change here without asking.",
      error && said(error, "danger"),
      grants.length === 0 && said("No agent has been given access."),
      grants.map((grant, i) => grantRow(v, grant, i)),
      proposes.length > 0 && said(`Agents only propose: ${proposes.map(titled).join(", ")}.`),
      !v.granting && row("grant-new", "Give access", "", button("grant-add", "New grant…", (cx) => v.set(cx, { granting: { harness: "pi", actions: [], project: 0 } }))),
    ),
    v.granting && granting(v),
    groups.length > 0 &&
      group(
        "What agents changed",
        "Each is one agent's saves to one thing.",
        groups.map((saves, i) =>
          row(
            `saves-${i}`,
            goal(saves.target, v),
            facts(plural(saves.commits, "save"), when(saves.last_ts)),
            saves.state === "undone" ? pill(["neutral", "Undone"]) : button(`saves-${i}-undo`, "Undo", (cx) => v.do(cx, { type: "grant_undo_group", group: saves.id })),
          ),
        ),
      ),
  ];
}

// ---- the way back ----

const RECENT = 8;

function history(v) {
  const undo = v.s.undo ?? {};
  const changes = (v.log.value?.items ?? []).filter((change) => change.undoable).slice(0, RECENT);
  return group(
    "Undo",
    "",
    row("undo-last", "Your last change here", undo.change_id > 0 ? titled(undo.area) : "Nothing to undo.", button("undo-last-go", "Undo", (cx) => v.undo(cx), { disabled: !(undo.change_id > 0) })),
    changes.map((change) =>
      row(`change-${change.change_id}`, change.summary || titled(change.action), facts(change.actor, when(change.ts)), button(`change-${change.change_id}-undo`, "Undo", (cx) => v.do(cx, { type: "ledger_undo", change_id: change.change_id }), { variant: "ghost" })),
    ),
    row("history-all", "Every change", "", button("history-open", "Open history", () => (v.leave(), run("atlas_tab_history_safety")), { variant: "ghost" })),
  );
}

export const safety = (v) => [
  permissions(v),
  confirmations(v),
  access(v),
  limits(v),
  memory(v),
  group("Scripts", "", row("control_token", "Copy a control token", "For scripts that use deckhand --ctl. It goes to the clipboard and is not shown.", button("control-token-copy", "Copy token", (cx) => v.do(cx, { type: "copy_control_token" }, () => toast("Copied", "success"))))),
  history(v),
];
