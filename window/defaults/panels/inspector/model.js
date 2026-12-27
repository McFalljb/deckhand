// What the agent sidebar shows of the core's views, as plain functions of them: which rows, their words and tones.

import { amount } from "../../lib/words.js";

/** @import { ActionItem, AgentRow, AgentTab, HeldWhy, Outcome, PanelRow, TabId, TabRow, TaskRow, Tone, TurnEnd } from "../../lib/protocol.gen.js" */
/** @import { DeckhandState } from "../../lib/store.js" */

/** An agent's tab: what waits in it, and its agent, which isn't there yet while it starts. @typedef {{ tab: TabId, shows: AgentTab, row?: AgentRow }} Agent */
/** A worker: a task of its harness's, an agent that Deckhand started, or both. @typedef {{ key: string, task?: TaskRow, agent?: AgentRow, steps: Worker[] }} Worker */

const NONE = Object.freeze([]);

// ---- the session ----

/** The session on screen: Atlas's own while Atlas is over another one. @param {DeckhandState} s */
const currentSession = ({ views: { desk, atlas } }) => (desk?.atlas_open ? atlas?.session : undefined) ?? desk?.session;

/** Whether nobody knows yet what is on screen: that isn't the same as nothing. @param {DeckhandState} s */
export const isUnread = (s) => {
  const { desk, atlas, sessions, tabs } = s.views;
  return !desk || (desk.atlas_open && !atlas) || Boolean(currentSession(s) && (!sessions || !tabs));
};

/** Whether what is shown is the last there was, and nothing can be sent. @param {DeckhandState} s */
export const isOffline = (s) => (/** @type {{ state: string } | undefined} */ (s.ui.core)?.state ?? "connected") !== "connected";

/** Views that were not read, by what is not seen without them: an empty place would say that there is nothing. */
const PARTS = /** @type {const} */ ([["agents", "Subagents and background shells"], ["plugins", "Panes of plugins"], ["workspaces", "Machines and Dry Docks"]]);
/** @param {DeckhandState} s */
export const missingOf = (s) => PARTS.filter(([name]) => !s.views[name]).map(([, what]) => what);

/** The machine that a row is of, by its id; `undefined` for one of this machine's. @param {DeckhandState} s */
const machineOf = (s, id) => s.views.workspaces?.machines.find((one) => one.machine === id?.split("@")[1]);

/** What the sidebar needs of the session on screen in one flat record, for `shallow`; null without one. @param {DeckhandState} s */
export function sessionOf(s) {
  const id = currentSession(s);
  const row = s.views.sessions?.[id];
  if (!row) return null;
  const machine = machineOf(s, id);
  const away = machine && machine.state !== "online";
  return { id, tab: (s.views.desk.session === id && s.views.desk.tab) || row.active, away: away ? machine.name : "" };
}

/** The Dry Dock that the session works in. @param {DeckhandState} s */
export const dockOf = (s) => s.views.workspaces?.docks.find((dock) => dock.project && dock.project === s.views.sessions?.[currentSession(s)]?.project);

/**
 * Where the conversation on screen can go on: the project of the same folder name on each machine that is online, which the
 * core finds (`elsewhere`). Flat, for `sameRows`.
 * @param {DeckhandState} s
 */
export function handoffOf(s) {
  const { sessions, projects, agents } = s.views;
  const session = sessions?.[currentSession(s)];
  const isPi = Object.values(agents ?? {}).some((agent) => agent.harness === "pi" && agent.conversation === session?.conversation);
  if (!session?.conversation || !isPi) return [];
  const targetMachine = (id) => (id?.includes("@") ? machineOf(s, id) : s.views.workspaces?.here);
  const all = (projects?.[session.project]?.elsewhere ?? NONE).map((id) => ({ row: projects[id], machine: targetMachine(id) })).filter(({ row, machine }) => row && machine);
  return all.map(({ row, machine }) => {
    const several = all.filter((one) => one.machine === machine).length > 1;
    return {
      label: `${machine.name} in ${row.name}${several ? ` (${row.folder})` : ""}`, online: machine.state === "online" || machine.state === "here",
      conversation: session.conversation, to: machine.machine, project: row.project, core: machine.core, folder: row.folder,
    };
  });
}

/** The document in front, and how many of its session are open; null while there is none. Flat, for `shallow`. @param {DeckhandState} s */
export function docOf(s) {
  const { tabs, docs, panes, sessions } = s.views;
  const id = currentSession(s);
  const front = tabs?.[sessionOf(s)?.tab];
  const textOf = (tab) => (tab?.shows.kind === "doc" && (tab.shows.view === "editor" || tab.shows.view === "page") ? tab.shows : undefined);
  if (!textOf(front)) return null;
  const files = new Set((panes?.[id]?.files?.nodes ?? NONE).flatMap((node) => (node.kind === "pane" ? node.tabs : NONE)));
  const isOfFiles = files.has(front.tab);
  const open = sessions[id].tabs.map((tab) => textOf(tabs[tab]) && files.has(tab) === isOfFiles && textOf(tabs[tab])).filter(Boolean);
  const isDirty = ({ doc }) => Boolean(docs?.[doc]) && docs[doc].saved !== docs[doc].rev;
  return { page: textOf(front).view === "page", own: !isOfFiles, name: front.title || "Untitled", dirty: isDirty(textOf(front)), open: open.length, unsaved: docs ? open.filter(isDirty).length : undefined };
}

// ---- its agents ----

/** The tabs of the session that have an agent, by their ids. For `shallow`. @param {DeckhandState} s @returns {Record<string, TabRow>} */
export const agentTabsOf = (s) => Object.fromEntries((s.views.sessions?.[currentSession(s)]?.tabs ?? NONE).map((id) => [id, s.views.tabs?.[id]]).filter(([, tab]) => tab?.shows.kind === "agent"));

/** Their agents, and whoever works for these. For `shallow`. @param {DeckhandState} s @returns {Record<string, AgentRow>} */
export function agentRowsOf(s) {
  const all = s.views.agents ?? {};
  /** @type {Record<string, AgentRow>} */
  const found = {};
  const take = (id) => {
    if (!all[id] || found[id]) return;
    found[id] = all[id];
    for (const { agent } of all[id].tasks ?? NONE) take(agent);
    for (const one of Object.values(all)) if (one.parent === id) take(one.agent);
  };
  for (const { shows } of Object.values(agentTabsOf(s))) if (shows.kind === "agent") take(shows.agent);
  return found;
}

/** Those whose work is shown: the one in front alone, or all of them while a shell is in front. @param {Agent[]} agents @param {TabId | undefined} tab */
export const inFront = (agents, tab) => {
  const active = agents.filter((agent) => agent.tab === tab);
  return active.length > 0 ? active : agents;
};

/**
 * Who works for an agent: the subagents of its harness, and the agents it started, each with those who work for it.
 * @param {AgentRow | undefined} of @param {Record<string, AgentRow>} rows @returns {Worker[]}
 */
export function crewOf(of, rows, seen = new Set()) {
  if (!of || seen.has(of.agent)) return [];
  const above = new Set(seen).add(of.agent);
  const tasks = (of.tasks ?? NONE).filter((task) => task.kind === "subagent");
  const named = new Set(tasks.map((task) => task.agent));
  const others = Object.values(rows).filter((row) => row.parent === of.agent && !named.has(row.agent) && !above.has(row.agent)).sort((a, b) => parseInt(a.agent.slice(4)) - parseInt(b.agent.slice(4)));
  return [
    ...tasks.map((task) => ({ key: task.task, task, agent: rows[task.agent] })),
    ...others.map((agent) => ({ key: agent.agent, task: undefined, agent })),
  ].map((one) => ({ ...one, steps: crewOf(one.agent, rows, above) }));
}

/** A worker and all under it. @param {Worker} one @returns {Worker[]} */
export const allOf = (one) => [one, ...one.steps.flatMap(allOf)];

/** What runs in the background of an agent: first what still does. @param {AgentRow | undefined} of */
export function shellsOf(of) {
  const all = (of?.tasks ?? NONE).filter((task) => task.kind !== "subagent");
  return [...all.filter((task) => task.ended === undefined), ...all.filter((task) => task.ended !== undefined).reverse()];
}

/** @type {Record<Outcome["result"], [Tone, string]>} */
const OUTCOMES = { done: ["success", "Done"], failed: ["danger", "Failed"], stopped: ["neutral", "Stopped"], lost: ["warning", "Lost"] };

/** How a task ended. Without an outcome its exit says it; with neither nobody knows. @param {TaskRow} task @returns {[Tone, string]} */
const endOf = ({ outcome, exit }) => (outcome ? OUTCOMES[outcome.result] : !exit ? ["neutral", "Ended"] : "code" in exit && exit.code === 0 ? OUTCOMES.done : OUTCOMES.failed);

/** @type {Record<TurnEnd, [Tone, string]>} */
const TURNS = { finished: ["success", "Done"], question: ["warning", "Waiting for you"], failed: ["danger", "Failed"], interrupted: ["neutral", "Interrupted"] };

/** What a worker is doing. @param {Pick<Worker, "task" | "agent">} worker @returns {[Tone, string]} */
export function crewState({ task, agent }) {
  if (task?.ended !== undefined) return endOf(task);
  const now = agent?.activity;
  switch (now?.state) {
    case "needs_user": return ["warning", "Waiting for you"];
    case "parked": return ["warning", "Waiting for its quota"];
    case "not_started": return ["neutral", "Not started"];
    case "unknown": return ["neutral", "Not known"];
    case "exited": return OUTCOMES[now.outcome.result];
    case "idle": return TURNS[now.after] ?? ["neutral", "Idle"];
    default: return (task?.stalled ?? agent?.stalled) === undefined ? ["info", "Working"] : ["warning", "Stands still"];
  }
}

/** How a shell is. @param {TaskRow} task @returns {[Tone, string]} */
export function shellState(task) {
  if (task.ended !== undefined) return endOf(task);
  if (task.stalled !== undefined) return ["warning", "Stands still"];
  return task.kind === "timer" ? ["neutral", "Waiting"] : ["info", "Running"];
}

/** @param {Worker} worker */
export const nameOf = ({ task, agent }) => [task?.title, agent?.title].find((name) => name?.trim()) ?? "Worker";

/** "2 working · 1 waiting", or how many there are. @param {Worker[]} crew */
export function crewCount(crew) {
  const words = crew.map((one) => crewState(one)[1]);
  const [working, waiting] = ["Working", "Waiting"].map((word) => words.filter((one) => one.startsWith(word)).length);
  return [working > 0 && `${working} working`, waiting > 0 && `${waiting} waiting`].filter(Boolean).join(" · ") || String(crew.length);
}

// ---- texts, numbers and times ----

/** How much of a task or an output is drawn, from its end. */
const TEXT_MAX = 4000;
export const ending = (text) => (text.length > TEXT_MAX ? `…${text.slice(-TEXT_MAX)}` : text);

const MINUTE = 60_000;
/** How long something ran, or runs: "45s", "12m", "1h 02m". @param {{ started?: number, ended?: number }} of */
export function elapsedOf({ started, ended } = {}, now = Date.now()) {
  if (started === undefined) return "";
  const ms = Math.max(0, (ended ?? now) - started);
  const minutes = Math.floor(ms / MINUTE);
  return minutes < 1 ? `${Math.floor(ms / 1000)}s` : minutes < 60 ? `${minutes}m` : `${Math.floor(minutes / 60)}h ${String(minutes % 60).padStart(2, "0")}m`;
}
/** When what `elapsedOf` says of any that runs is another: in so many ms, `Infinity` for never. @param {{ started?: number, ended?: number }[]} all */
export function changesIn(all, now = Date.now()) {
  const running = all.filter((one) => one?.started !== undefined && one.ended === undefined).map(({ started }) => Math.max(0, now - started));
  return Math.min(...running.map((ms) => (ms < MINUTE ? 1000 - (ms % 1000) : MINUTE - (ms % MINUTE))), Infinity);
}

const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
/** A moment as this machine's clock has it. (There is no `Intl` here.) @param {number | undefined} ms */
export function clock(ms, now = new Date()) {
  if (ms === undefined) return "";
  const at = new Date(ms);
  const time = [at.getHours(), at.getMinutes()].map((n) => String(n).padStart(2, "0")).join(":");
  return at.toDateString() === now.toDateString() ? time : `${MONTHS[at.getMonth()]} ${at.getDate()}, ${time}`;
}
/** A number of tokens as the cards write it: 950, 12k, 1.2M. */
const count = (n) => amount(n).replace(".0", "");
const exitOf = (exit) => (!exit ? "" : "code" in exit ? String(exit.code) : `Signal ${exit.signal}`);

/**
 * How full a context is; `undefined` where nobody said it, which isn't 0 %.
 * @param {number | undefined} used @param {number | undefined} window
 */
export function contextOf(used, window, estimated = false) {
  if (used === undefined) return undefined;
  const about = estimated ? "about " : "";
  return window > 0 ? { ratio: Math.min(1, used / window), short: `${count(used)} / ${count(window)}`, long: `${about}${count(used)} of ${count(window)} tokens · ${Math.round((100 * used) / window)}%` } : { ratio: 0, short: "", long: `${about}${count(used)} tokens` };
}
/** @param {AgentRow | undefined} row */
export const agentContext = (row) => contextOf(row?.context?.used, row?.context?.window, row?.context?.estimated);

/** A context that fills up: amber from 80%, red from 95%, as the meters of Usage. */
export const fillTone = (ratio) => (ratio >= 0.95 ? "danger" : ratio >= 0.8 ? "warning" : "info");

/** Names and values: only those there are. @param {[string, string | undefined | false][]} all @returns {[string, string][]} */
const known = (all) => /** @type {[string, string][]} */ (all.filter(([, value]) => value));

/** The line under a worker's name. @param {Worker} worker */
export const metaOf = ({ agent, steps }) => [agent?.model, agent?.thinking && `${agent.thinking} thinking`, steps.length > 0 && `${steps.length} ${steps.length === 1 ? "step" : "steps"}`].filter(Boolean).join(" · ");

/** The facts of a worker's details. @param {Worker} worker */
export const crewDetails = ({ task, agent }) =>
  known([
    ["Model", agent?.model], ["Thinking", agent?.thinking], ["Context", agentContext(agent)?.long], ["Account", agent?.account], ["Started", clock(task?.started)], ["Quiet since", clock(task?.stalled ?? agent?.stalled)],
    ["Folder", agent?.folder], ["Exit code", exitOf(task?.exit)],
  ]);

const KINDS = { command: "Command", watch: "Watch", timer: "Timer", detached: "Detached", subagent: "Subagent" };
/** The facts of a shell's details. @param {TaskRow} task */
export const shellDetails = (task) =>
  known([
    ["Status", shellState(task)[1]], [task.ended === undefined ? "Running for" : "Ran for", elapsedOf(task)], ["Quiet since", clock(task.stalled)], ["Exit code", exitOf(task.exit)], ["Started", clock(task.started)],
    ["Kind", KINDS[task.kind]], ["Shell", task.task],
  ]);

// ---- the panels that an agent sets ----

/** What is known of a row besides its line. @param {PanelRow} row */
export function factsOf({ chips, details = {}, cost, started, ended }) {
  const tokens = [[details.tokens_in, "in"], [details.tokens_out, "out"], [details.tokens_cached, "cached"]].filter(([n]) => n).map(([n, what]) => `${count(n)} ${what}`);
  return known([
    ["Details", chips?.map(({ label }) => label).join(" · ")], ["Thinking", details.thinking], ["Context", contextOf(details.context_used, details.context_window)?.long], ["Tokens", tokens.join(" · ")], ["Cost", cost],
    ["Skills", details.skills?.join(", ")], ["Started", clock(started)], [ended === undefined ? "Running for" : "Ran for", elapsedOf({ started, ended })], ["Folder", details.worktree ?? details.folder], ["Exit code", exitOf(details.exit)],
  ]);
}

/** A row's own actions, with the one its click has when none of them opens it. @param {PanelRow} row @returns {{ id?: string, label: string, tone?: Tone, asks_first?: boolean, prompt?: string }[]} */
export const actionsOf = ({ opens, actions = [] }) => (opens && !actions.some((action) => action.id === "open") ? [{ label: "Open output" }, ...actions] : actions);

// ---- action items ----

/** What the user answered, and the agent has yet to receive. `whole`: it can be given again as it is. @param {ActionItem} item */
export function answerOf({ asked, state }) {
  if (state.state !== "answered") return undefined;
  // (the core says the labels, and two can be the same: each stands for one option)
  const chosen = new Set();
  for (const label of state.chosen) chosen.add((asked.options ?? NONE).findIndex((option, i) => option.label === label && !chosen.has(i)));
  return { chosen, text: state.text ?? "", whole: !state.shortened && !chosen.has(-1) };
}

/** Why an answer isn't given at once: it goes when the agent's turn is over. @type {Partial<Record<HeldWhy, string>>} */
const WAITS = { not_running: "its agent is not running", starting: "its agent is starting", waiting_for_user: "its agent waits for you", parked: "its quota ran out", user_typing: "you are typing there" };
/** @param {AgentTab} shows */
export const waitsFor = (shows) => WAITS[shows.held_why] ?? "its agent gets it when its turn ends";

// ---- plugins ----

/** The panes of the running plugins that go beside the work. One made to be a tab or a dialog is not for here. For `sameRows`. @param {DeckhandState} s */
export const panesOf = (s) =>
  Object.values(s.views.plugins ?? {}).flatMap(({ about }) =>
    (about.state === "running" ? (about.adds?.panes ?? NONE) : NONE).filter((pane) => pane.kind === "panel" && pane.placement !== "tab" && pane.placement !== "modal").map((pane) => ({ mod: about.plugin, pane: pane.id, title: pane.title || pane.id })),
  );
