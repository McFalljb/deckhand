// What the work area shows of the store: the session on screen, its panes and its tabs. Nothing here
// draws or sends.

import { messageTo } from "../modals/agents.js";

/** @typedef {import("../../lib/store.js").DeckhandState} State */
/** @typedef {import("../../lib/store.js").Row} Row */
/** @typedef {"neutral" | "accent" | "success" | "warning" | "danger" | "info"} Tone */

export const HARNESSES = { pi: "pi", claude: "Claude Code", codex: "Codex", agy: "Antigravity", copilot: "Copilot" };
const HARNESS_ICONS = { pi: "pi", claude: "claude", codex: "codex", agy: "antigravity", copilot: "copilot" };
const KIND_ICONS = { shell: "terminal", terminal: "terminal", editor: "file", diff: "replace", changes: "replace", markdown: "book-open", image: "eye", browser: "browser", app: "app-tab", mod: "layout-dashboard", gpui: "layout-dashboard" };
const KIND_NAMES = { shell: "Shell", editor: "Editor", changes: "Changes", markdown: "Markdown", browser: "Browser", app: "App" };

// ---- tabs ----

/** An agent's process runs in it. */
export const isAgent = (tab) => tab?.kind === "pi" || tab?.kind === "claude";

export const iconOf = (tab) => HARNESS_ICONS[tab.harness] ?? HARNESS_ICONS[tab.kind] ?? (tab.kind === "editor" ? KIND_ICONS[surfaceKindOf(tab)] : KIND_ICONS[tab.kind]) ?? "file";

export const titleOf = (tab) => tab.title || HARNESSES[tab.harness] || KIND_NAMES[tab.kind] || "Tab";

/** @type {{ [kind: string]: import("deckhand").SurfaceKind }} */
const SURFACES = {
  pi: "terminal", claude: "terminal", codex: "terminal", agy: "terminal", copilot: "terminal", shell: "terminal", terminal: "terminal",
  changes: "diff", diff: "diff", markdown: "markdown", image: "image", browser: "browser", app: "app",
};
/** `is_image`, window/src/surfaces.rs. */
const IMAGE = /\.(png|jpe?g|gif|webp|bmp|svg|ico|avif|tiff?)$/i;

/**
 * The surface that shows a tab; null for one that has none. An editor tab's title is its file's name,
 * and says what it is compared with (`title_for`, src/core/fs_model.odin): the store has no path.
 */
export function surfaceKindOf(tab) {
  if (tab.kind !== "editor") return SURFACES[tab.kind] ?? null;
  return / ↔ (HEAD|disk)$/.test(tab.title) ? "diff" : IMAGE.test(tab.title) ? "image" : "editor";
}

/**
 * What a tab wants of the user, as its mark: an icon, its ink and its words.
 * @returns {{ icon: string, ink: "warning" | "danger" | "info" | "success", text: string } | null}
 */
export function markOf(tab) {
  if (tab.waiting) return { icon: "circle-alert", ink: "warning", text: "waiting for you" };
  if (tab.agent === "error") return { icon: "triangle-alert", ink: "danger", text: "stopped with an error" };
  if (tab.question) return { icon: "info", ink: "warning", text: "asked a question" };
  if (tab.unseen) return { icon: "bell", ink: "info", text: tab.done ? "finished, unread" : "unread" };
  if (tab.done) return { icon: "check", ink: "success", text: "finished" };
  return null;
}

/** Everything its strip shows of a tab, for a screen reader. */
export const describe = (tab) =>
  [
    titleOf(tab), tab.dirty && "unsaved changes", tab.preview && "preview", tab.pinned && "pinned", tab.status === "exited" && "exited", markOf(tab)?.text, tab.peer_muted && "peer messages muted",
    tab.opened_by_mod && `opened by mod ${tab.opened_by_mod}`,
  ].filter(Boolean).join(", ");

/** What the pointer on a tab says: why it ended, its agent's model, else its whole name, which the strip cuts off. */
export const tipOf = (tab) =>
  [tab.exit_message || (tab.model ? `${HARNESSES[tab.harness] ?? titleOf(tab)} · model ${tab.model}` : titleOf(tab)), tab.opened_by_mod && `Opened by mod ${tab.opened_by_mod}`].filter(Boolean).join(" · ");

export const bytesText = (n = 0) => (n >= 1024 ? `${(n / 1024).toFixed(1)} KB` : `${n} B`);

// ---- the session on screen ----

const NONE = Object.freeze([]);

/** 0: none. */
export const sessionIdOf = (s) => (s.desk.home_open ? s.sessions.home : s.desk.current_session) ?? 0;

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

/** Its tabs, without those the core keeps for Atlas's pages: they are in Atlas's own bar. For `shallow`. */
export function tabsOf(s) {
  const id = sessionIdOf(s);
  return id ? (s.tabs?.items ?? NONE).filter((tab) => tab.session === id && tab.kind !== "atlas_view") : NONE;
}

/**
 * Whether the session's IDE panes are on screen (its editors and changes) rather than its own: as
 * `visible_tree` in src/core/panes.odin has it.
 */
export function inIde(s) {
  const session = rowOf(s);
  if (!session || session.home || session.machine) return false;
  if (session.agent === "files" || s.desk.left_tab === "files") return true;
  if (s.desk.left_tab === "sessions") return false;
  return s.tabs?.items?.find((tab) => tab.id === session.active_tab)?.set === "ide";
}

/** What the open drawer is beside. A full work page can cover the IDE without changing its panes. */
export function ideHostOf(s) {
  const { ui, navigation, desk } = s;
  if (ui.ide_open !== true) return null;
  // Jobs and Mods open before their left tab arrives. Closing over Files would make overlays.sync
  // send a second tab change back to Sessions, undoing the request.
  if (desk.left_tab === "files" && ((ui.jobs_open && ui.jobs_pending) || (ui.mods_open && ui.mods_pending))) return "ide";
  if (desk.home_open || s.atlas.open || ui.atlas_open || ui.jobs_open || ui.mods_open ||
      ["jobs", "all_jobs", "mods", "services"].includes(navigation.left_tab ?? desk.left_tab) ||
      ["atlas", "jobs", "services"].includes(navigation.focus_widget)) return "page";
  // Opening a folder selects Files before it has a session or a first editor tab.
  if (desk.left_tab === "files" && !sessionIdOf(s)) return "ide";
  return inIde(s) ? "ide" : sessionIdOf(s);
}

/** The pane tree on screen: `{ active, focused, zoomed, panes, layout }`. */
export function treeOf(s) {
  const entry = s.panes?.sessions?.find((one) => one.session === sessionIdOf(s));
  return (inIde(s) ? entry?.ide : entry) ?? null;
}

/** Each pane with its tabs, in the strip's order. A session that never split has one pane, without an id. */
export function panesOf(tree, tabs, ide) {
  const own = tabs.filter((tab) => (tab.set === "ide") === ide);
  if (!tree?.panes?.length) return own.length ? [{ id: 0, active: own.some((tab) => tab.id === tree?.active) ? tree.active : own[0].id, tabs: own }] : [];
  return tree.panes.map((pane) => {
    const tabs = own.filter((tab) => tab.pane === pane.id);
    // the one in front may be of a page of Atlas's
    return { id: pane.id, active: tabs.some((tab) => tab.id === pane.active) ? pane.active : (tabs[0]?.id ?? 0), tabs };
  });
}

/**
 * The panes of the running mods that are made to be a tab: `contributes.panes` of `mods.ui_bundle`
 * (`mod_contributes_write`, src/core/mod_host.odin). `atlas.mods` lists the mods without them.
 */
export const modPanesOf = (s) =>
  s.mods.items.flatMap((mod) => (mod.contributes?.panes ?? []).filter(({ kind, placement }) => kind === "gpui" && placement === "tab").map(({ id, title }) => ({ mod: mod.id, pane: id, title: title || id })));

/**
 * Its project's name and whether that is a Dry Dock, its checkout's branch, and where it is when that is not plain: another machine, and
 * how its panes are split. For `shallow`.
 */
export function placeOf(s) {
  const session = rowOf(s);
  const project = s.workspaces.items?.find((one) => one.id === session?.project);
  const checkout = s.files?.worktrees?.find((one) => one.current);
  const tree = treeOf(s);
  const panes = tree?.panes?.length ?? 0;
  return {
    project: s.desk.workspace || (project?.group === "chats" ? "Chats" : project?.name || project?.label) || "",
    branch: checkout ? checkout.branch || "Detached HEAD" : project?.branch || "",
    worktree: checkout ? !checkout.main : false,
    chat: project?.group === "chats",
    dock: project?.kind === "dry_dock",
    at: [machineOf(s)?.name, tree?.zoomed ? "Zoomed" : panes > 1 && `${panes} panes`].filter(Boolean).join(" · "),
  };
}

/** The other machine the session is on; null for one of this Mac's. */
export function machineOf(s) {
  const no = rowOf(s)?.machine;
  return no ? (s.workspaces.machines?.find((one) => one.no === no) ?? null) : null;
}

/** Whether what it shows is of before: its machine is not connected. */
export const isAway = (machine) => Boolean(machine) && machine.status !== "online";

/** The modes of a project, by what each opens; the count of each is the core's, where it has one. For `shallow`. */
export function modesOf(s) {
  const { project_sessions, project_jobs, project_tools } = s.tabs ?? {};
  const label = (name, count) => (count > 0 ? `${name} ${count}` : name);
  return [label("Session", project_sessions), "IDE", label("Jobs", project_jobs), label("Tools", project_tools), "Settings"];
}

/** Where its project's name leads: the other sessions of the project, and the last one of each other project. */
export function placesOf(s) {
  const session = rowOf(s);
  const open = (s.sessions.open ?? NONE).filter((one) => !one.home);
  const last = (project) => open.filter((one) => one.project === project).reduce((best, one) => ((one.shown_at ?? 0) > (best?.shown_at ?? -1) ? one : best), null);
  const others = (s.workspaces.items ?? NONE).filter((one) => one.id !== session?.project).map((one) => ({ project: one, session: last(one.id) })).filter((one) => one.session);
  return [
    ...open.filter((one) => one.project === session?.project).map((one) => ({ id: one.id, label: one.title || "Untitled session", section: "Sessions of this project", detail: one.id === session?.id ? "on screen" : "" })),
    ...others.map(({ project, session }) => ({ id: session.id, label: project.group === "chats" ? "Chats" : project.name || project.label, section: "Other projects", detail: session.title || "" })),
  ];
}

/**
 * What the session is doing, the most pressing first.
 * @returns {[Tone, string]}
 */
export function statusOf(session) {
  if (session.waiting) return ["warning", "Waiting"];
  if (session.error) return ["danger", "Error"];
  if (session.question) return ["warning", "Blocked"]; // it goes on once its question is answered
  if (session.working) return ["info", "Running"];
  return session.done ? ["success", "Done"] : ["neutral", "Idle"];
}

/** The harness of a session: a pi one says it by its kind only. */
export const harnessOf = (session) => session.harness || (session.agent === "pi" ? "pi" : "");

/**
 * The command that gives the session another name; null when it cannot have one now.
 * @returns {import("deckhand").Command | null}
 */
export function renameOf(session, name) {
  if (!session?.pi_session_id || session.machine || session.home) return null;
  if (session.agent === "claude") return { type: "claude_rename", claude_session_id: session.pi_session_id, title: name };
  return session.pi_rename ? { type: "pi_rename", pi_session_id: session.pi_session_id, name } : null;
}

// ---- what can be done with a tab ----

const SIDES = { left: "on the left", right: "on the right", up: "above", down: "below" };

/** Whether the core lets a session's panes and tabs be moved: not Atlas's, and another machine's has one pane, whose id here is made up (`mirror_merge`, src/core/machine_mirror.odin). */
export const canArrange = (session) => !session.home && !session.machine;

/** Whether a tab closes on its own and moves in its strip: `main` closes with its session, and stays first. */
export const isLoose = (tab, main) => !tab.pinned && tab.id !== main;

/** The agents whose process starts again on the same conversation. */
const RESTARTS = new Set(["pi", "claude"]);

/** How the agent of a tab starts again. The core asks first while it works. @returns {{ label: string, command: import("deckhand").Command }} */
export function restartOf(session, tab) {
  if (tab.status === "exited") return { label: "Resume session", command: { type: tab.kind === "pi" ? "pi_restart" : "claude_restart", tab_id: tab.id } };
  return { label: tab.agent === "working" ? "Stop and restart" : "Restart session", command: { type: "restart_session", session: session.id, tab_id: tab.id } };
}

/** What a split of `pane` sends, with `tab` in the new pane, or with none a new shell; null when nothing can go there. */
export function splitOf(pane, ide, direction, tab) {
  const alone = !(pane?.tabs.length > 1);
  // a pane's only tab stays, and a shell is no neighbour of a file
  if (!pane || (alone && ide)) return null;
  return /** @type {import("deckhand").Command} */ ({ type: "split_pane", direction, ...(pane.id && { pane: pane.id }), ...(!alone && tab && { tab_id: tab.id }) });
}

/**
 * The menu of a tab in `pane` (one of `panesOf`): each entry with the commands it sends, one after the
 * other. The core has no pin for a tab, but a preview can be kept. `refused`: why its agent takes no message
 * (`refusalOf`, modals/agents.js), null without one; what writes one is the window's own, and is in `ui`.
 * @returns {{ id: string, label: string, section: string, disabled: boolean, detail?: string, ui?: Record<string, unknown>, commands: import("deckhand").Command[] }[]}
 */
export function tabActionsOf(session, tree, pane, tab, main, ide, refused = null) {
  const tab_id = tab.id;
  const at = pane.tabs.indexOf(tab);
  const loose = (one) => one && isLoose(one, main);
  const others = pane.tabs.filter((one) => one !== tab && loose(one));
  const entry = (section, id, label, enabled, ...commands) => ({ id, label, section, disabled: !enabled, commands });
  const split = (id, label, direction) => {
    const command = splitOf(pane, ide, direction, tab);
    return entry("Pane", id, label, command !== null, ...(command ? [command] : []));
  };
  const step = (by) => ({ type: "move_tab", tab_id, pane: pane.id, index: at + by });
  const panes = tree?.panes ?? [];
  const near = panes.find((one) => one.id === pane.id) ?? {};
  const next = panes.length > 1 ? panes[(panes.indexOf(near) + 1) % panes.length].id : 0;
  const restart = RESTARTS.has(tab.kind) ? restartOf(session, tab) : null;
  const closes = tab_id === main && !session.home && session.id;
  return [
    ...(canArrange(session)
      ? [
          split("split-right", "Split right", "right"),
          split("split-down", "Split down", "down"),
          entry("Move", "move-next", "Move to next pane", next !== 0, { type: "move_tab", tab_id, pane: next }),
          ...(panes.length > 2 ? Object.keys(SIDES).filter((side) => near[side]).map((side) => entry("Move", `pane-${side}`, `Move to the pane ${SIDES[side]}`, true, { type: "move_tab", tab_id, pane: near[side] })) : []),
          entry("Move", "move-left", "Move left", pane.id && loose(tab) && loose(pane.tabs[at - 1]), step(-1)),
          entry("Move", "move-right", "Move right", pane.id && loose(tab) && at < pane.tabs.length - 1, step(1)),
        ]
      : []),
    ...(refused !== null ? [{ ...entry("Tab", "message", "Message…", refused === ""), detail: refused, ui: messageTo({ tab: tab_id }) }] : []),
    ...(tab.preview ? [entry("Tab", "keep", "Keep open", true, { type: "keep_tab", tab_id })] : []),
    // (the user's in src/core/command_table.odin, but newer than the released commands the types are of)
    ...(tab.peer_supported ? [entry("Tab", "mute", tab.peer_muted ? "Unmute peer messages" : "Mute peer messages", true, /** @type {any} */ ({ type: "peer_set_mute", tab_id, muted: !tab.peer_muted }))] : []),
    ...(restart ? [entry("Tab", "restart", restart.label, true, restart.command)] : []),
    // the main tab closes with its session alone
    ...(closes ? [entry("Close", "close-session", "Close session", true, { type: "close_session", session: session.id })] : [entry("Close", "close", "Close tab", loose(tab), { type: "close_tab", tab_id })]),
    entry("Close", "close-others", "Close other tabs", others.length > 0, ...others.map((one) => ({ type: "close_tab", tab_id: one.id }))),
  ];
}

// A tab that is dragged is a path to the window, the only thing its elements carry: `/deckhand-tab/71/zsh`,
// whose last part is what is seen under the pointer.
const DRAGGED = /^\/deckhand-tab\/(\d+)\//;

export const dragOf = (tab) => [`/deckhand-tab/${tab.id}/${titleOf(tab).replaceAll("/", "∕")}`];

/** The id of the tab that was dropped; 0 for a file. */
export const droppedOf = (paths) => Number(DRAGGED.exec(paths[0] ?? "")?.[1] ?? 0);
