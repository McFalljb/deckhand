// What the IDE reads of the old core's views, as the work area had it before it moved to the new core. (goes with the old core:
// remove it when panels/ide/ migrates to v2 views)

/** An agent's process runs in it. */
export const isAgent = (tab) => tab?.kind === "pi" || tab?.kind === "claude";

/** 0: none. */
const sessionIdOf = (s) => (s.desk.home_open ? s.sessions.home : s.desk.current_session) ?? 0;

/**
 * Its row. The core leaves the Files session of a folder that is no project out of `open`
 * (`files_ad_hoc`), and such a folder has no session at all until a file of it is open: then
 * `desk.workspace` is its name, and the id is 0.
 */
function rowOf(s) {
  const id = sessionIdOf(s);
  const row = id ? s.sessions.open?.find((one) => one.id === id) : null;
  if (row || s.desk.home_open) return row;
  const files = s.desk.workspace || (id && (s.desk.files_focus || s.tabs?.items?.some((tab) => tab.session === id)));
  return files ? { id, agent: "files" } : null;
}

const FIELDS = ["id", "title", "home", "machine", "agent", "harness", "project", "pinned", "pi_rename", "pi_session_id", "cwd", "handoff", "waiting", "question", "error", "working", "done"];

/** Of its row only what is drawn or sent: the others move with every other session's. For `shallow`. */
export function sessionOf(s) {
  const row = rowOf(s);
  return row ? Object.fromEntries(FIELDS.map((field) => [field, row[field]])) : null;
}

/**
 * Whether the session's IDE panes are on screen (its editors and changes) rather than its own: as
 * `visible_tree` in src/core/panes.odin has it.
 */
function inIde(s) {
  const session = rowOf(s);
  if (!session || session.home || session.machine) return false;
  if (session.agent === "files" || s.desk.left_tab === "files") return true;
  if (s.desk.left_tab === "sessions") return false;
  return s.tabs?.items?.find((tab) => tab.id === session.active_tab)?.set === "ide";
}

/** The pane tree on screen: `{ active, focused, zoomed, panes, layout }`. */
export function treeOf(s) {
  const entry = s.panes?.sessions?.find((one) => one.session === sessionIdOf(s));
  return (inIde(s) ? entry?.ide : entry) ?? null;
}
