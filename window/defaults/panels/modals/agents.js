// What opens "Message", and what the sidebar and the work still ask of a tab before that, of the old core's views. The dialogs
// have their own of the new core's (message.js, notifications.js). (all but `messageTo` goes with the old core, or before that with T5)

const NONE = Object.freeze([]);
const tabsOf = (s) => s.tabs?.items ?? NONE;
const rowOf = (s, tab) => s.sessions.open?.find((one) => one.id === tab.session);
const isAgent = (tab) => tab.kind === "pi" || tab.kind === "claude";
const machineOf = (s, tab) => (tab.machine ? s.workspaces.machines?.find((one) => one.no === tab.machine) : null);

/** What `setUi` takes to open "Message": for a `tab`, for a `session`, or `{}` to choose from all agents. */
export const messageTo = (to) => ({ message_open: true, message_to: to });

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

/** How many messages of agents to each other wait for the user's word. */
export const approvalsOf = (s) => tabsOf(s).reduce((n, tab) => n + (tab.peer_notices ?? NONE).filter((one) => one.awaiting).length, 0);
