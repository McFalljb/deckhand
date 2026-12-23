// The agents that take a message from here, and the messages that wait for one: worked out from the core's views,
// for the menus, "Message" and the notifications. Nothing here draws or sends.

import { harness, statusOf, titleOf } from "../sidebar/model.js";

/** How many texts the core holds for a tab at most (`CLAUDE_HELD_MAX`, src/core/claude.odin). */
const HELD_MAX = 8;

const NONE = Object.freeze([]);
const tabsOf = (s) => s.tabs?.items ?? NONE;
const rowOf = (s, tab) => s.sessions.open?.find((one) => one.id === tab.session);
const isAgent = (tab) => tab.kind === "pi" || tab.kind === "claude";
const nameOf = (s, row, tab) => (row?.home ? s.sessions.agent_name || "Atlas" : titleOf(row ?? tab));
const machineOf = (s, tab) => (tab.machine ? s.workspaces.machines?.find((one) => one.no === tab.machine) : null);

/** What `setUi` takes to open "Message": for a `tab`, for a `session`, or `{}` to choose from all agents. */
export const messageTo = (to) => ({ message_open: true, message_to: to });

/** What an agent is called, by its name on the wire. */
const agentName = (id) => harness({ harness: id || "claude" })[1];

/**
 * A Codex that is too old for Deckhand's hooks: the core types nothing into its tab (`CODEX_PLAIN_REFUSAL`,
 * src/core/codex.odin). The view says it only by leaving a project's tab out of the peers
 * (`uv_tab_peer_supported`, src/core/ui_view_desk.odin); one of a chat never is one, and there the core answers.
 */
function isOldCodex(s, tab) {
  if (tab.harness !== "codex" || tab.machine || tab.peer_supported !== false) return false;
  const project = s.workspaces.items?.find((one) => one.id === rowOf(s, tab)?.project);
  return project !== undefined && project.group !== "chats";
}

/** Why the core would take no message for a tab now; "" when it would. `null`: there is no agent in it. */
export function refusalOf(s, tab) {
  if (!tab || !isAgent(tab)) return null;
  if (tab.harness === "agy") return "Antigravity takes none"; // `AGY_NO_TYPING`, src/core/agy.odin
  if (tab.machine && machineOf(s, tab)?.status !== "online") return "Its machine is offline";
  if (tab.status !== "running") return "Its agent is not running";
  return isOldCodex(s, tab) ? "Its Codex is too old" : "";
}

/** The same of a session, by all its agents: one that takes a message is enough. */
export function sessionRefusal(s, session) {
  const all = tabsOf(s).filter((tab) => tab.session === session).map((tab) => refusalOf(s, tab)).filter((why) => why !== null);
  return all.length === 0 ? null : all.includes("") ? "" : all[0];
}

/**
 * How it is, for its pill; `null` when that cannot be told. Of an agent that is not pi the core says only
 * that one of the session works: with several there it may be another.
 */
function pillOf(tab, row, alone) {
  const working = tab.agent === "working" || (tab.kind === "claude" && row?.working === true);
  const known = { waiting: tab.waiting, error: tab.agent === "error", question: tab.question, done: tab.done };
  if (working && tab.agent !== "working" && !alone && !known.waiting) return null;
  return statusOf({ ...known, working });
}

/** What becomes of a message, by what its agent does; `stop`: it is not taken now. @returns {{ stop?: string, note?: string }} */
function fateOf(tab, agent, pill) {
  // `Pi_Prompt` and `Claude_Prompt` in src/core
  if (tab.kind === "pi") {
    if (tab.waiting) return { stop: "pi waits for your answer. Until it has that, it takes no message." };
    return { note: pill?.[1] === "Running" ? "pi is at work, and gets this after its turn." : "" };
  }
  const held = tab.held_texts?.count ?? 0;
  if (held >= HELD_MAX) return { stop: `${held} messages wait for ${agent} already, and no more can.` };
  if (tab.waiting) return { note: `${agent} waits for your answer. This is held until it has that and its turn is over.` };
  // it goes at once then, unless something is typed in its tab: the answer says so
  if (held === 0 && ["Idle", "Done"].includes(pill?.[1] ?? "")) return {};
  return { note: `Held until ${agent} is idle and nothing is typed in its tab.${held > 0 ? ` ${held} ${held === 1 ? "waits" : "wait"} already.` : ""}` };
}

/** Every agent that takes a message, the last shown first and the one in front of the user last. */
export function takersOf(s) {
  const all = tabsOf(s).filter(isAgent);
  const front = s.desk.active_tab;
  return all
    .filter((tab) => refusalOf(s, tab) === "")
    .map((tab) => {
      const row = rowOf(s, tab);
      const project = s.workspaces.items?.find((one) => one.id === row?.project);
      const dock = s.workspaces.docks?.find((one) => one.project === project?.id);
      const [icon, agent] = harness({ harness: tab.harness || tab.kind });
      const alone = all.filter((one) => one.session === tab.session).length === 1;
      const name = nameOf(s, row, tab);
      const own = !alone && tab.title !== name && !agent.startsWith(tab.title ?? "") && tab.title; // which of them it is
      const pill = pillOf(tab, row, alone);
      return {
        tab: tab.id, session: tab.session, kind: tab.kind, away: tab.machine > 0, icon, agent, name, pill, shown: row?.shown_at ?? 0,
        about: [project?.group === "chats" ? "Chats" : dock?.name || project?.display || project?.name || project?.label, own, agent, machineOf(s, tab)?.name].filter(Boolean).join(" · "),
        ...fateOf(tab, agent, pill),
      };
    })
    .sort((a, b) => Number(a.tab === front) - Number(b.tab === front) || b.shown - a.shown);
}

// ---- what waits ----

/** How many messages of agents to each other wait for the user's word. */
export const approvalsOf = (s) => tabsOf(s).reduce((n, tab) => n + (tab.peer_notices ?? NONE).filter((one) => one.awaiting).length, 0);

/**
 * Why "Send now" would be refused for what a tab holds: it skips the wait for what the user typed, and no other
 * (`Claude_Held_Op`, src/core/claude.odin). The reason is in the core's own words, before the text's start.
 */
const BUSY = /: (.* (?:is working|is starting.*|is waiting for you|is not running in this tab|does not take pasted text now))$/;
const busyOf = (message = "") => BUSY.exec(message.split(" · “")[0])?.[1] ?? "";

const bytesText = (n = 0) => (n >= 1024 ? `${(n / 1024).toFixed(1)} KB` : `${n} B`);

/**
 * All that waits for an agent, in any session: first what the user has to approve, then what is queued by itself.
 * Of another agent's message (`mail`) the core tells who sent it and how long it is, never what it says.
 */
export function waitsOf(s) {
  const all = tabsOf(s).flatMap((tab) => {
    const { count = 0, message, who } = tab.held_texts ?? {};
    const mails = tab.peer_notices ?? NONE;
    if (count + mails.length === 0) return NONE;
    const [icon, agent] = harness({ harness: tab.harness || tab.kind });
    const to = { tab: tab.id, session: tab.session, name: nameOf(s, rowOf(s, tab), tab) };
    return [
      ...mails.map(({ mail_id, ask_id, from_harness, from_title, awaiting, bytes }) => ({
        ...to, mail: mail_id, icon: harness({ harness: from_harness })[0], awaiting: awaiting === true, muted: tab.peer_muted === true,
        title: `${from_title || agentName(from_harness)} ${ask_id ? "asks" : "writes to"} ${to.name}`,
        about: [agentName(from_harness), bytesText(bytes), ask_id && "expects a reply"].filter(Boolean).join(" · "),
      })),
      ...(count > 0 ? [{ ...to, mail: "", icon, count, title: to.name, about: message || `${count} from ${who || "Atlas"}`, busy: busyOf(message) || (tab.waiting ? `${agent} is waiting for you` : "") }] : []),
    ];
  });
  return all.sort((a, b) => Number(b.awaiting ?? false) - Number(a.awaiting ?? false));
}
