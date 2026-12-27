// The settings that are on or off: where each stands in the core's views, and the command that changes it.

import { described, facts, lacking, titled, valueOf } from "./model.js";
import { beside, row, toggle } from "./parts.js";

/** @typedef {import("../../lib/protocol.gen.js").Command} Command */
/** @typedef {ReturnType<typeof import("./model.js").viewsOf>} Shown */

/**
 * One of a view's: how it is in that, what is sent, and why it couldn't be read.
 * @template {Exclude<keyof Shown, "offline">} V
 * @param {V} view
 * @param {(view: Shown[V]) => boolean | undefined} read
 * @param {(on: boolean) => Command} request
 * @param {(view: Shown[V]) => string | undefined} [problem]
 */
const of = (view, read, request, problem) => ({
  request,
  /** @param {Shown} views */
  now: (views) => (views[view] ? read(views[view]) : undefined),
  /** @param {Shown} views */
  lacks: (views) => (views.offline ? "Not connected" : lacking(views[view], views[view] && read(views[view]), views[view] && problem?.(views[view]))),
});

/** What `setting.set` has as on or off. @param {"reduce_motion" | "dim_panes" | "keep_sessions" | "tidy_projects" | "atlas_notifications"} name */
const own = (name) => of("settings", (view) => valueOf(view, name), (value) => ({ type: "setting.set", setting: { name, value } }));

/** An extension of Deckhand's for pi. @param {string} extension */
const forPi = (extension) =>
  of("settings", (view) => view.extensions.find((one) => one.harness === "pi" && one.extension === extension)?.on, (on) => ({ type: "agent.extension", harness: "pi", extension, on }));

/** Whether a harness asks nobody, everywhere: not chosen is no. @param {string} harness */
const unasked = (harness) =>
  of(
    "settings",
    (view) => view.choices.find((one) => one.harness === harness && !one.project)?.skips_permissions ?? false,
    (on) => ({ type: "agent.configure", harness, set: { kind: "skip_permissions", on }, place: { default: true } }),
    (view) => view.choices_problem,
  );

/** Where Claude's usage is read. @param {"status_line" | "background"} way */
const usage = (way) => of("settings", (view) => view.usage_sources.find((one) => one.harness === "claude")?.[way], (on) => ({ type: "usage.set_sources", harness: "claude", [way]: on }));

export const SWITCHES = {
  reduce_motion: own("reduce_motion"),
  dim_panes: own("dim_panes"),
  keep_sessions: own("keep_sessions"),
  tidy_projects: own("tidy_projects"),
  claude_skip_permissions: unasked("claude"),
  codex_full_access: unasked("codex"),
  claude_usage_statusline: usage("status_line"),
  claude_usage_background: usage("background"),
  pi_ext_guardrails: forPi("guardrails"),
  pi_ext_shell: forPi("shell"),
  pi_ext_agents: forPi("agents"),
  pi_ext_model_rules: forPi("model-rules"),
  pi_ext_memory: forPi("memory"), // (no core has it any more: it goes with its row in tools.js)
  pi_ext_action_items: forPi("action-items"),
  mods_enabled: of("settings", (view) => view.plugins_on, (on) => ({ type: "plugin.set_enabled", on })),
  mod_allow_hide_rows: of("settings", (view) => view.plugins_hide_rows, (on) => ({ type: "plugin.allow_hide_rows", on })),
  atlas_learns: of("settings", (view) => view.memory_on, (on) => ({ type: "memory.set_enabled", on })),
  jobs_paused: of("jobs", (view) => view.paused, (on) => ({ type: on ? "job.pause" : "job.resume", which: { all: true } })),
  remote_machines: of("settings", (view) => view.machines_on, (on) => ({ type: "machine.set_enabled", on })),
  machines_reachable: of("settings", (view) => view.reachable, (on) => ({ type: "machine.set_reachable", on })),
  web_access: of("settings", (view) => view.web.on, (on) => ({ type: "web.set_access", on })),
  bell_dock: of("settings", (view) => valueOf(view, "notifications")?.dock_badge, (dock_badge) => ({ type: "setting.set", setting: { name: "notifications", value: { dock_badge } } })),
  agent_notify: own("atlas_notifications"),
  update_checks: of("status", (view) => view.update.checks, (on) => ({ type: "update.set_check", on })),
};

/** The switch that a refusal names by its command (`lift`): its setting, and what turns it on. @param {string} command */
export function switchOf(command) {
  const [id, found] = Object.entries(SWITCHES).find(([, { request }]) => request(true).type === command) ?? [];
  return found && { id, on: found.request(true) };
}

/** The switch of a setting alone, for where its words are not a row's. */
export function control(v, id, disabled = false) {
  const { request, now, lacks } = SWITCHES[id];
  return toggle(`${id}-switch`, now(v.views), (on, cx) => v.do(cx, request(on)), disabled || lacks(v.views) !== "");
}

/**
 * A setting that is on or off, in its own words unless others are given; nothing for one there is no more. `source`: what
 * decided it, after its hint.
 */
export function setting(v, id, { label, hint, source = "", disabled = false, beside: more } = /** @type {{ label?: string, hint?: string, source?: string, disabled?: boolean, beside?: import("gpui-kit").Element }} */ ({})) {
  if (!SWITCHES[id]) return null;
  const words = described(id);
  const it = control(v, id, disabled);
  return row(id, label ?? words.label ?? titled(id), facts(SWITCHES[id].lacks(v.views), hint ?? words.hint, source), more ? beside(more, it) : it);
}
