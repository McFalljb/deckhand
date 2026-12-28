// Safety & Agent Access: what agents and scripts may do by themselves, what the user approves of in words, who was given
// leave to change what, and the way back from a change.

import { Card, Icon, Row, Stack, Text } from "deckhand-ui";
import { run, toast } from "deckhand";
import { pageId } from "./harnesses.js";
import { HARNESSES, TABS, facts, harnessName, lacking, plural, titled, when } from "./model.js";
import { act, beside, block, button, columns, dim, group, line, note, option, paged, parts, pick, pill, row, said, spot, wide } from "./parts.js";

/** @typedef {import("./main.js").default} Settings */
/** @typedef {import("gpui-kit").Context} Context */
/** @typedef {import("../../lib/protocol.gen.js").Act} Act */
/** @typedef {import("../../lib/protocol.gen.js").AgentRole} AgentRole */
/** @typedef {import("../../lib/protocol.gen.js").Capability} Capability */
/** @typedef {import("../../lib/protocol.gen.js").Command} Command */
/** @typedef {import("../../lib/protocol.gen.js").Control} Control */
/** @typedef {import("../../lib/protocol.gen.js").Decision} Decision */
/** @typedef {import("../../lib/protocol.gen.js").GrantAction} GrantAction */
/** @typedef {import("../../lib/protocol.gen.js").GrantRow} GrantRow */
/** @typedef {import("../../lib/protocol.gen.js").Level} Level */
/** @typedef {import("../../lib/protocol.gen.js").Policy} Policy */
/** @typedef {import("../../lib/protocol.gen.js").PolicyChange} PolicyChange */
/** @typedef {import("../../lib/protocol.gen.js").PolicySet} PolicySet */
/** @typedef {import("../../lib/protocol.gen.js").ProjectId} ProjectId */
/** @typedef {import("../../lib/protocol.gen.js").Reach} Reach */
/** @typedef {import("../../lib/protocol.gen.js").UndoReply} UndoReply */
/** @typedef {ReturnType<typeof holds>} Here */

const quiet = /** @type {const} */ ({ variant: "ghost" });
const UNREAD = "Not read yet";

// ---- the words, and what the presets have ----

/** @type {Record<Level, [string, string]>} */
const LEVELS = {
  strict: ["Strict", "Agents ask before every change that matters, and can't write notes or skills."],
  balanced: ["Balanced", "Agents do what can be undone, and ask about the rest."],
  free: ["Free", "Agents rarely ask, and may delete for good."],
};
const LEVEL_IDS = /** @type {Level[]} */ (Object.keys(LEVELS));
/** @type {Record<Decision, string>} */
const DECISIONS = { deny: "Deny", ask: "Ask", allow: "Allow" };
/** @type {Record<Control, [string, string]>} */
const CONTROLS = {
  own_work: ["Its own work", "Only its own session, and the agents it started or may talk to."],
  workspace: ["Your workspace", "All your sessions, tabs, files and jobs, too."],
  deckhand: ["Deckhand itself", "Its settings, the library and the bell, too."],
};
/** @type {Record<Reach, [string, string]>} */
const REACHES = {
  own_session: ["Its session", "Only its own session."],
  same_project: ["Its project", "Every session of its project."],
  linked_projects: ["Linked projects", "Also the projects you linked to it."],
  all_local: ["This Mac", "Everything on this machine."],
  paired_machines: ["Your machines", "Your other machines, too."],
};
/** Whom a policy is for, and what they handle and how far they reach on every preset. @type {Record<AgentRole, [string, string, Control, Reach]>} */
const ROLES = {
  atlas: ["Atlas", "Deckhand's own agent.", "deckhand", "paired_machines"],
  tab_agent: ["Agents in tabs", "The agents you work with, and those they start.", "own_work", "linked_projects"],
  job: ["Jobs", "They run with nobody there to answer: Ask is a no unless an agent grant covers it (and always a no on Strict).", "workspace", "all_local"],
};
const ROLE_IDS = /** @type {AgentRole[]} */ (Object.keys(ROLES));
/** What there is to work in. @type {Record<Capability, [string, string]>} */
const AREAS = {
  app_tabs: ["App tabs", "Open app tabs, read them and click in them."],
  workspace: ["Workspace", "See sessions and tabs, arrange them, and use shells."],
  browser: ["Browser", "Open web pages in Deckhand, read them and act on them."],
  agents: ["Agents", "Start other agents and talk to them."],
  files: ["Files", "Read, open, change and delete files through Deckhand."],
  git: ["Git", "See branches and changes through Deckhand."],
  memory: ["Memory", "Search and save notes, and search old chats."],
  library: ["Library", "See and change skills, agent profiles, instructions and tools."],
  jobs: ["Jobs", "See, write and run jobs."],
  services: ["Services", "See, start and stop services."],
};
const AREA_IDS = /** @type {Capability[]} */ (Object.keys(AREAS));

// (each on Strict, on Balanced and on Free)
const ASKED = /** @type {Decision[]} */ (["ask", "ask", "ask"]);
const ALWAYS = /** @type {Decision[]} */ (["allow", "allow", "allow"]);
const NOT_ON_STRICT = /** @type {Decision[]} */ (["deny", "allow", "allow"]);
const ASKED_ON_STRICT = /** @type {Decision[]} */ (["ask", "allow", "allow"]);
const ASKED_UNTIL_FREE = /** @type {Decision[]} */ (["ask", "ask", "allow"]);
/** The kinds of change, and what the presets have for Atlas, an agent in a tab, a job and a script. The core says only what holds, so what a preset would take away is told by this. (A test holds it to the core's own.) @type {Record<Act, [string, string, Decision[][]]>} */
const ACTS = {
  close_tab: ["Close tabs", "Close a tab or session in which something still runs or isn't saved.", [ASKED, ASKED, ASKED, ASKED]],
  restart_agent: ["Restart agents", "Restart another agent, or have it reload its settings.", [ASKED_UNTIL_FREE, ASKED, ASKED_UNTIL_FREE, ASKED]],
  change_settings: ["Change settings", "Such as the model an agent starts with.", [ASKED_UNTIL_FREE, ASKED, ASKED_UNTIL_FREE, ASKED]],
  quit: ["Quit Deckhand", "", [ASKED, ASKED, ASKED, ASKED]],
  delete: ["Delete", "Files, checkouts, jobs, or something in the library for good.", [ASKED_UNTIL_FREE, ASKED, ASKED_UNTIL_FREE, ASKED]],
  write_files: ["Write files elsewhere", "Create, move or copy files outside its own project.", [ASKED_UNTIL_FREE, ASKED, ASKED_UNTIL_FREE, ALWAYS]],
  open_link: ["Open links", "Open a link from a document in a browser.", [ASKED, ASKED, ASKED, ASKED]],
  write_library: ["Change the library", "Skills, agent profiles, tools, templates or jobs. This can be undone.", [ASKED_ON_STRICT, ASKED, ASKED_ON_STRICT, ASKED]],
  write_note: ["Write notes", "Save a note for later agents, or replace one.", [NOT_ON_STRICT, NOT_ON_STRICT, NOT_ON_STRICT, NOT_ON_STRICT]],
  curate_notes: ["Sort notes", "Pin, move or forget notes.", [ASKED_ON_STRICT, NOT_ON_STRICT, NOT_ON_STRICT, NOT_ON_STRICT]],
  write_skill: ["Write skills", "", [NOT_ON_STRICT, NOT_ON_STRICT, NOT_ON_STRICT, NOT_ON_STRICT]],
  customise: ["Change instructions", "What every agent is told, or where a skill is offered.", [ASKED_UNTIL_FREE, ASKED_UNTIL_FREE, ASKED_UNTIL_FREE, ASKED_UNTIL_FREE]],
  message_agent: ["Message other agents", "Write to an agent that it didn't start.", [ALWAYS, ASKED_ON_STRICT, ALWAYS, ALWAYS]],
};
const ACT_IDS = /** @type {Act[]} */ (Object.keys(ACTS));

/** @param {Level} level @returns {Policy} */
export function presetOf(level) {
  const acts = (/** @type {number} */ who) => Object.fromEntries(ACT_IDS.map((act) => [act, ACTS[act][2][who][LEVEL_IDS.indexOf(level)]]));
  const role = (/** @type {AgentRole} */ id, /** @type {number} */ who) => ({ control: ROLES[id][2], reach: ROLES[id][3], capabilities: Object.fromEntries(AREA_IDS.map((area) => [area, id === "job" && area === "services" ? "deny" : "allow"])), acts: acts(who) });
  return /** @type {Policy} */ ({ level, roles: Object.fromEntries(ROLE_IDS.map((id, who) => [id, role(id, who)])), scripts: { acts: acts(3) } });
}

// ---- what holds, and what the user chose of it ----

/** What holds in a project, or without one in every project that chose nothing else. What was not read yet is `undefined`. @param {Settings} v @param {ProjectId | ""} [project] */
function holds(v, project = "") {
  const all = v.views.settings?.policy;
  const own = all?.within.find((one) => one.project === project);
  const place = /** @type {PolicySet["place"]} */ (project ? { project } : { default: true });
  const unread = all?.unread.some((one) => "default" in one || one.project === project) === true;
  return { all, project, place, unread, level: (own ?? all)?.level, names: (own ?? all)?.names, policy: own ? own.policy : all?.set?.everywhere };
}

/** All that a policy comes to but its level, a choice to each. One that isn't there is a no. @param {Policy} policy */
const choices = ({ roles, scripts }) => [
  ...ROLE_IDS.flatMap((role) => {
    const { control = "own_work", reach = "own_session", capabilities, acts } = roles[role] ?? {};
    return [
      { kind: "control", role, control, value: control },
      { kind: "reach", role, reach, value: reach },
      ...AREA_IDS.map((capability) => ({ kind: "capability", role, capability, value: capabilities?.[capability] ?? "deny" })),
      ...ACT_IDS.map((act) => ({ kind: "act", role, act, value: acts?.[act] ?? "deny" })),
    ];
  }),
  ...ACT_IDS.map((act) => ({ kind: "script", role: /** @type {const} */ ("scripts"), act, value: scripts.acts[act] ?? "deny" })),
];

/** What is otherwise than in any of these presets: beside that of its own level, what the user chose. (Scripts belong to no project.) @param {Here} at @param {Level[]} presets */
const besides = ({ policy, project }, ...presets) => {
  const all = presets.map((level) => choices(presetOf(level)));
  return choices(policy).filter(({ kind, value }, i) => all.every((preset) => preset[i].value !== value) && !(project && kind === "script"));
};

const who = (/** @type {AgentRole | "scripts"} */ role) => (role === "scripts" ? "Scripts" : ROLES[role][0]);

/** One choice in words, without whose it is. @param {{ kind: string, control?: Control, reach?: Reach, capability?: Capability, act?: Act, decision?: Decision, value?: string }} choice */
const wordsOf = ({ control, reach, capability, act, value, decision }) =>
  control ? `Handles: ${CONTROLS[control][0]}` : reach ? `Reach: ${REACHES[reach][0]}` : `${capability ? AREAS[capability][0] : ACTS[act][0]}: ${DECISIONS[decision ?? value]}`;

/** What a change is called, for whoever asks for it. @param {PolicyChange} change */
export function named(change) {
  if (change.kind === "follow") return "Nothing of its own";
  if (change.kind === "preset") return facts(change.role && who(change.role), LEVELS[change.preset][0]);
  return `${who(change.kind === "script" ? "scripts" : change.role)} · ${wordsOf(change)}`;
}

/** Whether one explicit project policy change sets this slot. @param {PolicyChange} change @param {ReturnType<typeof choices>[number]} one */
const touchedBy = (change, one) =>
  change.kind === "preset" ? !change.role || change.role === one.role :
  change.kind === "control" || change.kind === "reach" ? change.kind === one.kind && change.role === one.role :
  change.kind === "capability" ? "capability" in one && change.role === one.role && change.capability === one.capability :
  change.kind === "act" ? "act" in one && one.kind === "act" && change.role === one.role && change.act === one.act : false;

/** What of the user's own choices is lost with a change: a preset sets anew all that it covers. "" for one that takes nothing else away. @param {Settings} v @param {PolicySet} set */
export function loses(v, { change, place }) {
  if (change.kind !== "preset" && change.kind !== "follow") return "";
  const at = holds(v, "project" in place ? place.project : "");
  if (at.unread || !at.policy) return `What you chose before ${at.unread ? "could not be read" : "was not read yet"}, so nobody can say what is lost.`;
  const lost = change.kind === "follow" ? (at.all.set?.projects.find(({ project }) => project === at.project)?.changes ?? []).map(named) : lostTo(at, change);
  return lost.length > 0 ? `These choices of yours are lost: ${lost.join("; ")}.` : "None of your own choices is lost.";
}

/** The choices that a preset takes away, together for each it is about. A role that has all of another preset is said by that. @param {Here} at @param {import("../../lib/protocol.gen.js").PolicyPreset} preset */
function lostTo(at, { preset, role }) {
  const [own, base, next] = [choices(at.policy), choices(presetOf(at.level)), choices(presetOf(preset))];
  const every = at.project && at.all.set?.everywhere ? choices(at.all.set.everywhere) : null;
  const projChanges = at.project ? (at.all.set?.projects.find(({ project }) => project === at.project)?.changes ?? []) : [];
  const lost = own.filter((one, i) => !(at.project && one.kind === "script") && (!role || one.role === role) && one.value !== next[i].value && (one.value !== base[i].value || (every !== null && one.value !== every[i].value) || projChanges.some((ch) => touchedBy(ch, one))));
  return [...new Set(lost.map(({ role }) => role))].map((role) => {
    const whole = role !== "scripts" && at.names[role] !== "custom" && at.names[role] !== at.level;
    const its = whole ? titled(at.names[role]) : lost.filter((one) => one.role === role).map(wordsOf).join(", ");
    return `${who(role)} (${its})`;
  });
}

/** @param {Settings} v @param {string} project */
const projectName = (v, project) => (!v.views.projects ? UNREAD : v.views.projects[project]?.name ?? "A project that is gone");

/** Sends a change, unless the one before it isn't there yet, or nothing can be sent. @param {Settings} v @param {Context} cx @param {Command} command @param {import("./main.js").Then} [then] */
const send = (v, cx, command, then) => void (v.may(command.type) && v.do(cx, command, then));
/** One of some values. Only words while it isn't known, or can't be changed. @param {Settings} v @param {string} id @param {string[][]} options @param {string | undefined} now @param {(value: string) => Command} change */
const choose = (v, id, options, now, change) => (now === undefined || !v.may(change(now).type) ? dim(now === undefined ? lacking(v.views.settings, now) : options.find(([own]) => own === now)?.[1] ?? titled(now)) : pick(id, options, now, (value, cx) => send(v, cx, change(value))));
const labels = (/** @type {Record<string, [string, ...unknown[]]>} */ words) => Object.entries(words).map(([id, [label]]) => [id, label]);
const decide = Object.entries(DECISIONS);

// ---- permissions ----

/** Asks before a preset is chosen, for one role or for all: it takes other choices away. @param {Settings} v @param {Context} cx @param {Here} at @param {Level} preset @param {AgentRole} [role] */
function askPreset(v, cx, at, preset, role) {
  if (!v.may("policy.set") || !at.policy) return;
  const set = /** @type {PolicySet} */ ({ change: { kind: "preset", preset, ...(role && { role }) }, place: at.place });
  const [label, means] = LEVELS[preset];
  const where = at.project ? ` in ${projectName(v, at.project)}` : "";
  v.confirm(cx, {
    title: `${label} for ${role ? who(role) : at.project ? "all agents" : "all agents and scripts"}${where}?`,
    get message() {
      return [means, loses(v, set), !at.project && (v.views.settings?.policy.within.length ?? 0) > 0 && "Projects with choices of their own keep those."].filter(Boolean).join(" ");
    },
    label: `Choose ${label}`,
    command: { type: "policy.set", ...set },
  });
}

/** The three presets beside each other. What was chosen besides is no fourth one. The one that is on can be chosen too: it takes back what was set otherwise since. @param {Settings} v @param {Here} at */
function levels(v, at) {
  const own = at.policy && !at.unread ? besides(at, at.level) : [];
  const free = at.policy && v.may("policy.set");
  return [
    columns(
      220,
      LEVEL_IDS.map((id) => {
        const [label, means] = LEVELS[id];
        const on = at.level === id && Boolean(at.policy) && own.length === 0 && !at.unread;
        const mark = on && Icon.new("circle-check").ink("accent");
        const words = Stack.new().flex_1().min_w_0().spacing("xs").child(Text.new(label).size("lg").weight("semibold")).child(note(means));
        return free ? option(`${label} permission level`, on, (cx) => askPreset(v, cx, at, id), words, mark) : Card.new().inset("sm").flex_1().child(Row.new().align("start").spacing("sm").child(words).children(mark ? [mark] : []));
      }),
    ),
    !at.policy && note(lacking(v.views.settings, undefined)),
    own.length > 0 && note(`Custom: ${plural(own.length, "choice")} of yours ${own.length === 1 ? "differs" : "differ"} from ${LEVELS[at.level][0]}. What ${LEVELS[at.level][0]} forbids beyond these lists still holds.`, "primary"),
  ];
}

/** @param {Settings} v @param {Here} at @param {AgentRole} id */
function role(v, at, id) {
  const [label, about] = ROLES[id];
  const own = at.policy?.roles[id];
  const name = at.names?.[id];
  const set = (/** @type {object} */ change) => /** @type {Command} */ ({ type: "policy.set", change: { ...change, role: id }, place: at.place });
  const lists = `${id}-lists`;
  const open = v.unfolded === lists;
  const decided = Object.values({ ...own?.capabilities, ...own?.acts });
  const many = (/** @type {Decision} */ decision) => decided.filter((one) => one === decision).length;
  return group(
    label,
    about,
    row(
      `${id}-preset`,
      "Preset",
      "All of what is below, at once.",
      beside(pill(at.unread ? ["warning", "Could not be read"] : name === "custom" ? ["info", "Custom"] : ["neutral", name ? LEVELS[name][0] : lacking(v.views.settings, name)]), LEVEL_IDS.map((level) => act(v, "policy.set", `${id}-preset-${level}`, LEVELS[level][0], (cx) => askPreset(v, cx, at, level, id), { ...quiet, disabled: !at.policy }))),
    ),
    spot("policy-reach", row(`${id}-reach`, "Reach", own ? REACHES[own.reach][1] : "", choose(v, `${id}-reach-pick`, labels(REACHES), own?.reach, (reach) => set({ kind: "reach", reach })))),
    spot("policy-control", row(`${id}-control`, "What it may handle", own ? CONTROLS[own.control][1] : "", choose(v, `${id}-control-pick`, labels(CONTROLS), own?.control, (control) => set({ kind: "control", control })))),
    spot("policy-areas", row(lists, "Areas and changes", own ? `${many("allow")} allowed, ${many("ask")} asked about, ${many("deny")} denied. The strictest that applies counts.` : lacking(v.views.settings, own), button(`${lists}-show`, open ? "Hide" : "Show", (cx) => v.unfold(lists, cx), quiet))),
    open && [
      wide(note("Areas: what it may work in", "primary")),
      AREA_IDS.map((capability) => row(`${id}-area-${capability}`, ...AREAS[capability], choose(v, `${id}-area-${capability}-pick`, decide, own && (own.capabilities[capability] ?? "deny"), (decision) => set({ kind: "capability", capability, decision })))),
      wide(note("Changes: which need a yes, in any area", "primary")),
      ACT_IDS.map((change) => row(`${id}-act-${change}`, ACTS[change][0], ACTS[change][1], choose(v, `${id}-act-${change}-pick`, decide, own && (own.acts[change] ?? "deny"), (decision) => set({ kind: "act", act: change, decision })))),
    ],
  );
}

/** @param {Settings} v @param {Here} at */
function scripts(v, at) {
  const own = at.policy?.scripts.acts;
  const open = v.unfolded === "scripts";
  return group(
    "Scripts",
    "Programs that use deckhand --ctl. They belong to no project.",
    row("confirm_policy", "Changes by scripts", own ? `${plural(ACT_IDS.filter((id) => own[id] === "ask").length, "kind")} asked about` : lacking(v.views.settings, own), button("scripts-show", open ? "Hide" : "Show", (cx) => v.unfold("scripts", cx), quiet)),
    open && ACT_IDS.map((id) => row(`script-act-${id}`, ACTS[id][0], ACTS[id][1], choose(v, `script-act-${id}-pick`, decide, own && (own[id] ?? "deny"), (decision) => /** @type {Command} */ ({ type: "policy.set", change: { kind: "script", act: id, decision }, place: { default: true } })))),
    row("control_token", "Copy a control token", "It goes to the clipboard and is not shown.", act(v, "token.copy_control", "control-token-copy", "Copy token", (cx) => send(v, cx, { type: "token.copy_control" }, () => toast("Copied", "success")))),
  );
}

/** Gives a project the policy of every project again. @param {Settings} v @param {string} id @param {ProjectId} project */
const follow = (v, id, project) =>
  act(v, "policy.set", id, "Follow every project", (cx) => {
    const set = /** @type {PolicySet} */ ({ change: { kind: "follow" }, place: { project } });
    v.confirm(cx, { title: `Have ${projectName(v, project)} follow every project?`, get message() { return loses(v, set); }, label: "Follow", command: { type: "policy.set", ...set } });
  }, quiet);

/** Where nobody can read what the user chose: neither a default nor nothing. @param {Settings} v */
const unreadable = (v) => {
  const places = v.views.settings?.policy.unread ?? [];
  return (
    places.length > 0 &&
    group(
      "Could not be read",
      "A newer Deckhand wrote what you chose here. Until you choose anew, agents ask before everything there and get no further than their own session.",
      places.map((place) => ("default" in place ? row("unread-every", "Every project", "Choose a preset for every project below.", beside(v.ruled !== "" && show(v, "unread-every-show", ""))) : row(`unread-${place.project}`, projectName(v, place.project), "", beside(v.projectOf(place.project) && show(v, `unread-${place.project}-show`, place.project), follow(v, `unread-${place.project}-follow`, place.project))))),
    )
  );
};

/** The way to the policy of a project, or of every project. @param {Settings} v @param {string} id @param {ProjectId | ""} project */
const show = (v, id, project) => button(id, project ? "Choose…" : "Show every project", (cx) => v.turn(cx, { ruled: project }), quiet);

/** The projects, those with a policy of their own first. @param {Settings} v @param {Here} at */
function projects(v, { all }) {
  const isRead = (/** @type {ProjectId} */ id) => !all?.unread.some((place) => "project" in place && place.project === id); // (the others are said above)
  const own = (all?.within ?? []).map(({ project }) => project).filter(isRead);
  const others = v.localProjects().map(({ id }) => id).filter((id) => isRead(id) && !own.includes(id));
  return group(
    "Projects",
    "What a project chose goes before what is above, for the agents that work in it.",
    spot("policy-projects", said(!all || !v.views.projects ? UNREAD : own.length > 0 ? `${plural(own.length, "project")} with permissions of ${own.length === 1 ? "its" : "their"} own.` : "None has permissions of its own.")),
    all && paged(v, "policy-projects", [...own, ...others], (id) => {
      const changes = all.set?.projects.find(({ project }) => project === id)?.changes ?? [];
      return row(`policy-${id}`, projectName(v, id), own.includes(id) ? changes.map(named).join("; ") : "Follows every project.", beside(own.includes(id) && follow(v, `policy-${id}-follow`, id), v.projectOf(id) && show(v, `policy-${id}-show`, id)));
    }),
  );
}

/** @param {Settings} v */
function permissions(v) {
  const at = holds(v, v.ruled);
  const back = v.ruled !== "" && show(v, "policy-back", "");
  if (v.ruled && !v.projectOf(v.ruled)) return group("", "", row("policy-place", projectName(v, v.ruled), "Nothing can be chosen for it here.", back));
  const own = v.ruled && at.all?.within.some(({ project }) => project === v.ruled);
  return [
    v.ruled && group("", "", row("policy-place", `Only in ${projectName(v, v.ruled)}`, own ? "It has permissions of its own." : "It follows every project until you choose something here.", beside(own && follow(v, "policy-follow", v.ruled), back))),
    unreadable(v),
    block("How much agents may do by themselves", "", spot("permission_level", Stack.new().spacing("sm").children(levels(v, at).flat().filter(Boolean)))),
    ROLE_IDS.map((id) => role(v, at, id)),
    !v.ruled && [scripts(v, at), projects(v, at)],
  ];
}

// ---- approvals ----

const TOLD = "It is an instruction to agents, not a wall: it gives them no permission and holds nothing back.";
/** @type {[string, string][]} */
const RULES = [["auto", "When it runs"], ["always", "Always"], ["never", "Never"]];

/** @param {Settings} v @param {Context} cx */
const askApproval = (v, cx) =>
  v.ask(cx, {
    title: "New standing approval",
    description: `Agents are told it when they start, and after a compaction. ${TOLD}`,
    submit: "Approve",
    fields: [
      projectField(v),
      { key: "text", label: "What you approve", hint: "One short sentence, such as “merge and push without asking”." },
      { key: "role", label: "Who is told", kind: "choice", value: "", options: [["", "Every agent of the project"], ...labels(ROLES)], optional: true },
    ],
    check: ({ project, text }) => gone(v, project) || ([...text].length > 200 ? "At most 200 characters: every session reads it." : ""),
    run: ({ project, text, role }) => /** @type {Command} */ ({ type: "standing_approval.add", project, text, which: role ? { role } : { all: true } }),
  });

/** @param {Settings} v */
function approvals(v) {
  const set = v.views.settings?.policy.set;
  const closing = (v.views.settings?.settings ?? []).flatMap((one) => (one.name === "close_confirm" ? [one.value] : []));
  return [
    group(
      "Standing approvals",
      "What you approve of in a project, in your own words. Every session there is told.",
      said(`${TOLD} Deckhand doesn't check a git push, so an agent can push with or without one.`, "warning"),
      set?.approvals.map(({ id, project, text, role, granted_at }) =>
        row(`approval-${id}`, text, facts(projectName(v, project), role ? ROLES[role][0] : "Every agent", when(granted_at / 1000)), act(v, "standing_approval.revoke", `approval-${id}-revoke`, "Revoke", (cx) => send(v, cx, { type: "standing_approval.revoke", approval: id }), quiet)),
      ),
      row("approval-new", set ? (set.approvals.length > 0 ? "Another approval" : "None yet") : lacking(v.views.settings, set), "", act(v, "standing_approval.add", "approval-add", "New approval…", (cx) => askApproval(v, cx), { disabled: !set })),
    ),
    group(
      "When you close a tab",
      "Whether Deckhand asks you first.",
      closing.length === 0 && spot("confirm_close", said(lacking(v.views.settings, undefined))),
      closing.map(({ kind, rule, harness }, i) => {
        const id = facts("close", kind, harness).replaceAll(" · ", "-");
        const one = row(id, facts(titled(kind), harness && harnessName(pageId(harness))), "", choose(v, `${id}-rule`, RULES, rule, (rule) => /** @type {Command} */ ({ type: "setting.set", setting: { name: "close_confirm", value: { kind, rule, ...(harness && { harness }) } } })));
        return i === 0 ? spot("confirm_close", one) : one;
      }),
    ),
  ];
}

// ---- agent access ----

/** @type {Record<GrantAction, string>} */
const ACTIONS = { layout: "Layout", theme: "Themes", keybinding: "Keys", plugin_source: "Mods", skill: "Skills", agent_profile: "Subagents", instructions: "Instructions", memory: "Notes" };
const LASTS = { until_revoked: "Until you revoke it", session: "Until Deckhand's core stops", once: "Once" };
/** @type {Partial<Record<GrantRow["state"], Parameters<typeof pill>[0]>>} */
const STATES = { active: ["success", "Active"], suspended: ["warning", "Stopped: too many undone"] };

/** The project a form is for: the one on screen unless another is chosen. @param {Settings} v */
const projectField = (v) => ({ key: "project", label: "Project", kind: /** @type {const} */ ("choice"), value: v.projectOf(v.planTarget.id)?.id ?? "", options: [["", "Choose a project…"], ...v.localProjects().map(({ id, name, cwd }) => [id, facts(name, cwd)])] });
/** (It is not replaced by another.) @param {Settings} v @param {string} project */
const gone = (v, project) => (project && !v.projectOf(project) ? "That project is gone: choose another." : "");

/** What a grant is for, which the core names `kind:id`. @param {Settings} v @param {string} target */
function goal(v, target) {
  const [, kind, id] = /^([^:]*):?(.*)$/s.exec(target);
  return (kind === "project" && v.views.projects?.[id]?.name) || `${titled(kind)} ${id}`.trim() || "Not said";
}

/** @param {Settings} v @param {GrantRow} grant @param {number} i */
function grantRow(v, { grant, harness, profile, actions, targets, lasts, state, last_used }, i) {
  const id = `grant-${i}`;
  const live = ["active", "paused", "suspended"].includes(state);
  const open = v.unfolded === id;
  const does = (/** @type {"pause" | "resume" | "revoke"} */ what) => act(v, `grant.${what}`, `${id}-${what}`, titled(what), (cx) => send(v, cx, { type: `grant.${what}`, grant }), quiet);
  return [
    row(
      id,
      facts(harnessName(pageId(harness)), profile),
      facts(actions.map((action) => ACTIONS[action] ?? titled(action)).join(", "), targets.map((target) => goal(v, target)).join(", "), LASTS[lasts], last_used && `Used ${when(last_used / 1000)}`),
      beside(pill(STATES[state] ?? ["neutral", titled(state)]), live && [actions.length > 1 && button(`${id}-narrow`, open ? "Done" : "Narrow…", (cx) => v.unfold(id, cx), quiet), does(state === "active" ? "pause" : "resume"), does("revoke")]),
    ),
    open &&
      live &&
      wide(
        note("Take one away. It cannot be given back to this grant."),
        line(actions.map((action) => act(v, "grant.narrow", `${id}-less-${action}`, `Not ${ACTIONS[action] ?? titled(action)}`, (cx) => send(v, cx, { type: "grant.narrow", grant, actions: /** @type {[GrantAction]} */ (actions.filter((own) => own !== action)) }), { ...quiet, disabled: actions.length < 2 }))),
      ),
  ];
}

/** Parses comma- or line-separated `kind:name` grant targets. @param {string} raw */
const parseTargets = (raw) => [...new Set(raw.split(/[,\n]/).map((s) => s.trim()).filter(Boolean))];
/** Checks that named grant targets are well-formed concrete items (project scope comes solely from the selector). @param {string} raw */
function badTargets(raw) {
  const items = parseTargets(raw);
  if (items.length === 0) return "Name at least one item, such as skill:tidy.";
  if (items.some((one) => !/^[^:\s]+:.+$/.test(one))) return "Each target is kind:name, such as skill:tidy.";
  if (items.some((one) => one.startsWith("project:"))) return "Choose the project above; list only named items here, such as skill:tidy.";
  return "";
}

/** @param {Settings} v @param {Context} cx */
const askGrant = (v, cx) =>
  v.ask(cx, {
    title: "New grant",
    description: "The agent can change these named items in one project without asking. What the permissions deny stays denied.",
    submit: "Grant",
    fields: [
      { key: "harness", label: "Agent", kind: "choice", value: "pi", options: Object.entries(HARNESSES).map(([id, { name }]) => [id === "agy" ? "antigravity" : id, name]) },
      projectField(v),
      { key: "actions", label: "It may change", kind: "many", options: Object.entries(ACTIONS) },
      { key: "targets", label: "Named things", hint: "Comma-separated kind:name targets (for example: skill:tidy, theme:midnight). A grant never covers everything." },
      { key: "lasts", label: "How long", kind: "choice", value: "until_revoked", options: Object.entries(LASTS) },
    ],
    summary: ({ harness, project }) => project && facts(harnessName(pageId(harness)), projectName(v, project), project),
    check: ({ project, targets }) => gone(v, project) || badTargets(targets),
    run: ({ harness, project, actions, targets, lasts }) => /** @type {Command} */ ({ type: "grant.create", harness, profile: "default", actions: /** @type {[GrantAction]} */ (actions.split("\n")), targets: /** @type {[string]} */ ([`project:${project}`, ...parseTargets(targets)]), lasts }),
  });

/** Says what came of an undo. (Without a reply it was done already.) @param {Partial<UndoReply>} reply */
function undid({ undone, skipped = [], conflict, suspended }) {
  if (conflict || undone?.length === 0) toast(`Nothing was undone: ${conflict?.target ?? "it"} was changed again since.`, "warning");
  else toast(skipped.length > 0 ? `Undone, but for ${skipped.join(", ")}` : "Undone", skipped.length > 0 ? "warning" : "success");
  if (suspended) toast("That agent's access is stopped: too many of its changes were undone.", "warning");
}

/** Why a list that is asked for is not there. @param {{ error?: string } | null} read @param {string} [problem] */
const missing = (read, problem) => (!read ? said(UNREAD) : (read.error || problem) && said(`Could not be read: ${read.error || problem}`, "danger"));

/** @param {Settings} v */
function access(v) {
  const { grants, groups = [], propose_only, problem } = v.access ?? {};
  const author = (/** @type {string} */ id) => {
    const of = grants.find(({ grant }) => grant === id);
    return of ? facts(harnessName(pageId(of.harness)), of.profile) : "Access that has ended";
  };
  return [
    group(
      "Agent access",
      "What an agent may change here without asking.",
      missing(v.access, problem),
      grants?.length === 0 && !problem && said("No agent has been given access."),
      grants?.map((grant, i) => grantRow(v, grant, i)),
      propose_only && said(`Agents only propose now: ${propose_only}`, "warning"),
      row("grant-new", "Give access", "", act(v, "grant.create", "grant-add", "New grant…", (cx) => askGrant(v, cx), { disabled: !grants })),
    ),
    groups.length > 0 &&
      group(
        "What agents changed",
        "Each is one agent's saves to one thing.",
        groups.map(({ group, grant, target, changes, last, state }, i) =>
          row(
            `saves-${i}`,
            goal(v, target),
            facts(author(grant), plural(changes, "save"), when(last / 1000)),
            state === "undone" ? pill(["neutral", "Undone"]) : beside(state === "conflict" && pill(["warning", "Changed since"]), act(v, "grant.undo_group", `saves-${i}-undo`, "Undo", (cx) => send(v, cx, { type: "grant.undo_group", group }, undid))),
          ),
        ),
      ),
  ];
}

// ---- the way back ----

const RECENT = 12;

/** Who made a change. @param {import("../../lib/protocol.gen.js").Caller} [by] */
const maker = (by) => (!by ? "Outside Deckhand" : by.kind === "agent" ? ROLES[by.role][0] : by.kind.startsWith("user") ? "You" : by.kind === "plugin" ? by.plugin : titled(by.kind));

/** @param {Settings} v */
function history(v) {
  const { changes, unreadable, recovered } = v.history ?? {};
  const undoable = (changes ?? []).filter(({ undoable }) => undoable).slice(0, RECENT);
  const last = v.undoable && changes?.find(({ change }) => change === v.lastChange);
  const what = (/** @type {import("../../lib/protocol.gen.js").LedgerRow} */ { summary, action, path }) => summary || facts(titled(action), path);
  return group(
    "Undo",
    "",
    row("undo-last", "Your last change here", v.undoable ? (last ? what(last) : "It can be undone.") : "Nothing that can be undone.", act(v, "ledger.undo", "undo-last-go", "Undo", (cx) => v.undo(cx), { disabled: !v.undoable })),
    missing(v.history, unreadable),
    recovered && said(`An older record was taken: ${recovered}`, "warning"),
    changes && !unreadable && undoable.length === 0 && said("No other change can be undone."),
    undoable.map((one) => row(`change-${one.change}`, what(one), facts(maker(one.by), when(one.at / 1000)), act(v, "ledger.undo", `change-${one.change}-undo`, "Undo", (cx) => send(v, cx, { type: "ledger.undo", what: { kind: "change", change: one.change } }, undid), quiet))),
    row("history-all", "Every change", "", button("history-open", "Open history", () => (v.leave(), run("atlas_tab_history_safety")), quiet)),
  );
}

/** @param {Settings} v */
export const safety = (v) => [parts("safety-kinds", TABS.safety, v.tab, (tab, cx) => v.turn(cx, { tab }), v.compact), [permissions, approvals, access, history][v.tab](v)];
