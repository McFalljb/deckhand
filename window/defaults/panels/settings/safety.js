// Safety & Agent Access: what agents may do by themselves, when Deckhand asks, who was given leave to do
// what, and the way back from a change.

import { Icon, Select, Stack, Text } from "deckhand-ui";
import { run, toast } from "deckhand";
import { CALLERS, CLASSES, TABS, facts, harnessName, nameOf, plural, titled, when } from "./model.js";
import { beside, block, button, columns, group, line, note, option, parts, pick, pill, row, said, spot, toggle, wide } from "./parts.js";

const LEVELS = [["strict", "Strict"], ["balanced", "Balanced"], ["free", "Free"]];
/** What each comes to, in short: `PERMISSION_LEVEL_DESCRIPTIONS` in `src/core/safety_dial.odin` has all of it. */
const MEANS = {
  strict: ["Agents propose, you decide.", "Asks before edits, settings, files, restarts and deletes."],
  balanced: ["What can be undone runs by itself.", "Asks before settings, files, restarts and deletes."],
  free: ["Atlas works without asking.", "Deletes for good, too: those cannot be undone."],
};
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

/** The three levels beside each other. The one that is on can be chosen too: it takes back what was set otherwise since. */
function levels(v, level) {
  return columns(
    220,
    LEVELS.map(([id, label]) =>
      option(
        `${label} permission level`,
        id === level,
        (cx) => v.do(cx, setLevel(id)),
        Stack.new().flex_1().min_w_0().spacing("xs").child(Text.new(label).size("lg").weight("semibold")).children(MEANS[id].map((text, i) => note(text, i === 0 ? "primary" : "muted"))),
        id === level && Icon.new("circle-check").ink("accent"),
      ),
    ),
  );
}

function permissions(v) {
  const safety = v.s.safety ?? {};
  const level = safety.permission_level ?? "balanced";
  return [
    block("How much agents may do by themselves", "", spot("permission_level", levels(v, level)), safety.permission_summary && note(safety.permission_summary), safety.trust_root_note && note(safety.trust_root_note)),
    group(
      "One by one",
      safety.dials_mixed ? "These differ from each other." : "Each follows the level above until you set it.",
      wide(
        columns(
          200,
          DIALS.map(([area, label, hint]) =>
            spot(
              `dial-${area}`,
              Stack.new()
                .spacing("xs")
                .child(Text.new(label).weight("medium"))
                .child(note(hint))
                .child(pick(`dial-${area}-level`, LEVELS, safety[`dial_${area}`] ?? "balanced", (level, cx) => v.do(cx, { type: "set_safety_dial", area, level }))),
            ),
          ),
        ),
        safety.dials_mixed && line(button("permission-level-all", `Make all ${titled(level)}`, (cx) => v.do(cx, setLevel(level)), { variant: "ghost" })),
      ),
    ),
  ];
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
      policy.length > 0 && row("confirm_policy", "Asked by", custom > 0 ? `${plural(custom, "rule")} of your own.` : "As the permission level says.", pick("confirm-caller-pick", Object.entries(CALLERS), caller, (caller, cx) => v.set(cx, { caller }))),
      policy.filter((rule) => rule.caller === caller).map((rule) =>
        row(`confirm-${rule.class}`, CLASSES[rule.class] ?? titled(rule.class), "", pick(`confirm-${rule.class}-mode`, MODES, rule.mode, (mode, cx) => v.do(cx, { type: "set_confirm_policy", caller, class: rule.class, mode }))),
      ),
    ),
    closing.length > 0 &&
      group(
        "When you close a tab",
        "Whether Deckhand asks first.",
        closing.map(({ tab_kind, rule }, i) => {
          const one = row(`close-${tab_kind}`, titled(tab_kind), "", pick(`close-${tab_kind}-rule`, RULES, rule, (rule, cx) => v.do(cx, { type: "set_close_confirm", tab_kind, rule })));
          return i === 0 ? spot("confirm_close", one) : one;
        }),
      ),
  ];
}

// ---- agent access ----

/** What a grant is for, which the core names `kind:id` (`grant_target_name` in `src/core/delegation.odin`). */
function goal(target, v) {
  const [, kind, id] = /^([^:]*):?(.*)$/s.exec(String(target ?? ""));
  const project = kind === "project" && v.localProjects().find((project) => String(project.id) === id);
  return project ? nameOf(project) : `${titled(kind)} ${id}`.trim() || "Not said";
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

/** The switches of a new grant: for the project on screen, unless another is chosen. One that is gone is not replaced by another. */
function granting(v) {
  const now = v.granting;
  const harness = v.grantAgent.value();
  const project = v.projectOf(Number(v.grantee.value() || 0));
  const change = (cx, fields) => v.set(cx, { granting: { ...now, ...fields } });
  return group(
    "New grant",
    "The agent can change these in one project without asking, until you revoke it.",
    row("grant-agent", "Agent", "", Select.new(v.grantAgent).label("Agent of the grant").w(200).on_change((_, cx) => void cx.notify())),
    row("grant-project", "Project", project ? project.cwd : "Choose the project it is for.", Select.new(v.grantee).label("Project of the grant").w(200).on_change((_, cx) => void cx.notify())),
    wide(
      note("It may change:"),
      line(Object.entries(ACTIONS).map(([action, label]) => toggle(`grant-action-${action}-on`, now.actions.includes(action), (on, cx) => change(cx, { actions: on ? [...now.actions, action] : now.actions.filter((own) => own !== action) })).label(label))),
    ),
    row(
      "grant-go",
      now.actions.length > 0 ? plural(now.actions.length, "kind of change", "kinds of change") : "Choose what it may change.",
      project ? facts(harnessName(harness), `In ${project.name}`) : "",
      beside(
        button("grant-cancel", "Cancel", (cx) => v.set(cx, { granting: null }), { variant: "ghost" }),
        button(
          "grant-create",
          "Grant",
          (cx) =>
            v.projectOf(project.id)
              ? v.do(cx, { type: "grant_create", harness, profile: "default", actions: now.actions, targets: [`project:${project.id}`], duration: "until_revoked", created_from: "ui_action" }, (_, cx) => v.set(cx, { granting: null }))
              : toast("That project is gone: choose another", "warning"),
          { variant: "primary", disabled: now.actions.length === 0 || !project },
        ),
      ),
    ),
  );
}

/** Starts a grant for the project on screen. */
const newGrant = (v, cx) => {
  v.grantee.set_value(String(v.projectOf(v.planTarget.id)?.id ?? 0));
  v.grantAgent.set_value("pi");
  v.set(cx, { granting: { actions: [] } });
};

/** Whose saves a group is of: the agent of its grant, which may have been revoked since. */
const author = (saves, grants) => {
  const agent = grants.find(({ id }) => id === saves.grant)?.agent;
  return agent ? facts(harnessName(agent.harness), agent.profile) : `Grant ${saves.grant}, revoked`;
};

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
      !v.granting && row("grant-new", "Give access", "", button("grant-add", "New grant…", (cx) => newGrant(v, cx))),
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
            facts(author(saves, grants), plural(saves.commits, "save"), when(saves.last_ts)),
            saves.state === "undone" ? pill(["neutral", "Undone"]) : button(`saves-${i}-undo`, "Undo", (cx) => v.do(cx, { type: "grant_undo_group", group: saves.id })),
          ),
        ),
      ),
  ];
}

// ---- the way back ----

const RECENT = 12;

function history(v) {
  const undo = v.s.undo ?? {};
  const changes = (v.log.value?.items ?? []).filter((change) => change.undoable).slice(0, RECENT);
  return group(
    "Undo",
    "",
    row("undo-last", "Your last change here", v.undoable ? titled(undo.area) : "Nothing that can be undone.", button("undo-last-go", "Undo", (cx) => v.undo(cx), { disabled: !v.undoable || v.sending > 0 })),
    changes.map((change) =>
      row(`change-${change.change_id}`, change.summary || titled(change.action), facts(change.actor, when(change.ts)), button(`change-${change.change_id}-undo`, "Undo", (cx) => v.do(cx, { type: "ledger_undo", change_id: change.change_id }), { variant: "ghost" })),
    ),
    row("history-all", "Every change", "", button("history-open", "Open history", () => (v.leave(), run("atlas_tab_history_safety")), { variant: "ghost" })),
  );
}

const token = (v) =>
  group("Scripts", "", row("control_token", "Copy a control token", "For scripts that use deckhand --ctl. It goes to the clipboard and is not shown.", button("control-token-copy", "Copy token", (cx) => v.do(cx, { type: "copy_control_token" }, () => toast("Copied", "success")))));

export const safety = (v) => [
  parts("safety-kinds", TABS.safety, v.tab, (tab, cx) => v.turn(cx, { tab }), v.compact),
  [(v) => [permissions(v), token(v)], confirmations, access, (v) => [history(v)]][v.tab](v),
];
