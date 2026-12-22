// The settings that are on or off: the command each sends, and where it is read when the core shows it
// more directly than in its registry.

import { facts, titled } from "./model.js";
import { beside, row, toggle } from "./parts.js";

/** @typedef {import("deckhand").Command} Command */

/** @param {string} name @returns {(on: boolean) => Command} */
const extension = (name) => (on) => ({ type: "set_pi_extension", name, on });

/** @type {Record<string, [(on: boolean) => Command, ((s: any) => boolean | undefined)?]>} */
const SWITCHES = {
  reduce_motion: [(on) => ({ type: "set_reduce_motion", on }), (s) => s.reduce_motion],
  dim_panes: [(on) => ({ type: "set_dim_panes", on }), (s) => (s.dim_panes_off === undefined ? undefined : !s.dim_panes_off)],
  keep_sessions: [(on) => ({ type: "set_keep_sessions", on })],
  tidy_projects: [(on) => ({ type: "set_tidy_projects", on })],
  claude_skip_permissions: [(on) => ({ type: "set_claude_default_flags", harness: "claude", skip_permissions: on })],
  codex_full_access: [(on) => ({ type: "set_claude_default_flags", harness: "codex", skip_permissions: on })],
  claude_usage_statusline: [(on) => ({ type: "set_claude_usage", statusline: on })],
  claude_usage_background: [(on) => ({ type: "set_claude_usage", background: on })],
  pi_ext_guardrails: [extension("guardrails")],
  pi_ext_shell: [extension("shell")],
  pi_ext_agents: [extension("agents")],
  pi_ext_model_rules: [extension("model-rules")],
  pi_ext_memory: [extension("memory")],
  pi_ext_action_items: [extension("action-items")],
  mods_enabled: [(on) => ({ type: "set_mods_enabled", on }), (s) => s.safety?.mods_enabled],
  mod_allow_hide_rows: [(on) => ({ type: "set_mod_allow_hide_rows", on })],
  atlas_learns: [(on) => ({ type: "set_atlas_learns", on }), (s) => s.safety?.atlas_learns],
  prompt_recall_enabled: [(on) => ({ type: "set_prompt_recall", on })],
  jobs_paused: [(on) => (on ? { type: "jobs_pause" } : { type: "jobs_resume" })],
  remote_machines: [(on) => ({ type: "set_remote_machines", on }), (s) => s.machines?.enabled],
  machines_reachable: [(on) => ({ type: "set_machines_reachable", on }), (s) => s.machines?.reachable],
  web_access: [(on) => ({ type: "set_web_access", on }), (s) => s.web?.enabled],
  bell_dock: [(on) => ({ type: "set_notifications", dock: on })],
  agent_notify: [(on) => ({ type: "set_notify", on })],
  update_checks: [(on) => ({ type: "set_update_check", on }), (s) => (s.updates?.checks_off === undefined ? undefined : !s.updates.checks_off)],
};

/** The switch of a setting alone, for where its words are not a row's. */
export function control(v, id, disabled = false) {
  const [request, read] = SWITCHES[id];
  return toggle(`${id}-switch`, read?.(v.s) ?? v.item(id).value, (on, cx) => v.do(cx, request(on)), disabled);
}

/** A setting that is on or off, in the registry's words unless others are given. `source`: what decided it, after its hint. */
export function setting(v, id, { label, hint, source = "", disabled = false, beside: more } = /** @type {{ label?: string, hint?: string, source?: string, disabled?: boolean, beside?: any }} */ ({})) {
  const item = v.item(id);
  const applies = facts(item.hint, item.badge);
  const own = control(v, id, disabled);
  return row(id, label ?? item.label ?? titled(id), facts(hint ?? applies, source), more ? beside(more, own) : own);
}
