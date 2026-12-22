// What the work area shows of the store: the session on screen, its panes and its tabs. Nothing here
// draws or sends.

/** @typedef {import("../../lib/store.js").DeckhandState} State */
/** @typedef {import("../../lib/store.js").Row} Row */
/** @typedef {"neutral" | "accent" | "success" | "warning" | "danger" | "info"} Tone */

export const HARNESSES = { pi: "pi", claude: "Claude Code", codex: "Codex", agy: "Antigravity", copilot: "Copilot" };
const HARNESS_ICONS = { pi: "pi", claude: "claude", codex: "codex", agy: "antigravity", copilot: "copilot" };
const KIND_ICONS = { shell: "terminal", terminal: "terminal", editor: "file", diff: "replace", changes: "replace", markdown: "book-open", image: "eye", browser: "browser", app: "app-tab", mod: "layout-dashboard", gpui: "layout-dashboard" };
const KIND_NAMES = { shell: "Shell", editor: "Editor", changes: "Changes", markdown: "Markdown", browser: "Browser", app: "App", atlas_view: "Atlas" };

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
 * @returns {{ icon: string, ink: "warning" | "danger" | "info", text: string } | null}
 */
export function markOf(tab) {
  if (tab.waiting) return { icon: "circle-alert", ink: "warning", text: "waiting for you" };
  if (tab.agent === "error") return { icon: "triangle-alert", ink: "danger", text: "stopped with an error" };
  if (tab.question) return { icon: "info", ink: "warning", text: "asked a question" };
  if (tab.unseen) return { icon: "bell", ink: "info", text: "unread" };
  return null;
}

/** Everything its strip shows of a tab, for a screen reader. */
export const describe = (tab) =>
  [titleOf(tab), tab.dirty && "unsaved changes", tab.preview && "preview", tab.pinned && "pinned", tab.status === "exited" && "exited", markOf(tab)?.text].filter(Boolean).join(", ");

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

/** For `shallow`. */
export function tabsOf(s) {
  const id = sessionIdOf(s);
  return id ? (s.tabs?.items ?? NONE).filter((tab) => tab.session === id) : NONE;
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

/** The pane tree on screen: `{ active, focused, zoomed, panes, layout }`. */
export function treeOf(s) {
  const entry = s.panes?.sessions?.find((one) => one.session === sessionIdOf(s));
  return (inIde(s) ? entry?.ide : entry) ?? null;
}

/** Each pane with its tabs, in the strip's order. A session that never split has one pane, without an id. */
export function panesOf(tree, tabs, ide) {
  const own = tabs.filter((tab) => (tab.set === "ide") === ide);
  if (!tree?.panes?.length) return own.length ? [{ id: 0, active: tree?.active || own[0].id, tabs: own }] : [];
  return tree.panes.map((pane) => ({ id: pane.id, active: pane.active, tabs: own.filter((tab) => tab.pane === pane.id) }));
}

/**
 * The panes of the running mods that are made to be a tab: `contributes.panes` of `mods.ui_bundle`
 * (`mod_contributes_write`, src/core/mod_host.odin). `atlas.mods` lists the mods without them.
 */
export const modPanesOf = (s) =>
  s.mods.items.flatMap((mod) => (mod.contributes?.panes ?? []).filter(({ kind, placement }) => kind === "gpui" && placement === "tab").map(({ id, title }) => ({ mod: mod.id, pane: id, title: title || id })));

/** Its project's name and its checkout's branch. For `shallow`. */
export function placeOf(s) {
  const session = rowOf(s);
  const project = s.workspaces.items?.find((one) => one.id === session?.project);
  const checkout = s.files?.worktrees?.find((one) => one.current);
  return {
    project: s.desk.workspace || (project?.group === "chats" ? "Chats" : project?.name || project?.label) || "",
    branch: checkout ? checkout.branch || "Detached HEAD" : project?.branch || "",
    worktree: checkout ? !checkout.main : false,
  };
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

/**
 * The menu of a tab in `pane` (one of `panesOf`): each entry with the commands it sends, one after the
 * other. The core has no pin for a tab, but a preview can be kept.
 * @returns {{ id: string, label: string, section: string, disabled: boolean, commands: import("deckhand").Command[] }[]}
 */
export function tabActionsOf(session, tree, pane, tab, main) {
  const tab_id = tab.id;
  const at = pane.tabs.indexOf(tab);
  const loose = (one) => one && isLoose(one, main);
  const others = pane.tabs.filter((one) => one !== tab && loose(one));
  const entry = (section, id, label, enabled, ...commands) => ({ id, label, section, disabled: !enabled, commands });
  const split = (direction) => ({ type: "split_pane", direction, ...(pane.id && { pane: pane.id }), tab_id });
  const step = (by) => ({ type: "move_tab", tab_id, pane: pane.id, index: at + by });
  const near = tree?.panes?.find((one) => one.id === pane.id) ?? {};
  return [
    ...(canArrange(session)
      ? [
          // a pane's only tab has nothing to split from
          entry("Move", "split-right", "Move to split right", pane.tabs.length > 1, split("right")),
          entry("Move", "split-down", "Move to split down", pane.tabs.length > 1, split("down")),
          entry("Move", "move-left", "Move left", pane.id && loose(tab) && loose(pane.tabs[at - 1]), step(-1)),
          entry("Move", "move-right", "Move right", pane.id && loose(tab) && at < pane.tabs.length - 1, step(1)),
          ...Object.keys(SIDES).filter((side) => near[side]).map((side) => entry("Move", `pane-${side}`, `Move to the pane ${SIDES[side]}`, true, { type: "move_tab", tab_id, pane: near[side] })),
        ]
      : []),
    ...(tab.preview ? [entry("Tab", "keep", "Keep open", true, { type: "keep_tab", tab_id })] : []),
    entry("Tab", "close", "Close", loose(tab), { type: "close_tab", tab_id }),
    entry("Tab", "close-others", "Close others", others.length > 0, ...others.map((one) => ({ type: "close_tab", tab_id: one.id }))),
  ];
}

// A tab that is dragged is a path to the window, the only thing its elements carry: `/deckhand-tab/71/zsh`,
// whose last part is what is seen under the pointer.
const DRAGGED = /^\/deckhand-tab\/(\d+)\//;

export const dragOf = (tab) => [`/deckhand-tab/${tab.id}/${titleOf(tab).replaceAll("/", "∕")}`];

/** The id of the tab that was dropped; 0 for a file. */
export const droppedOf = (paths) => Number(DRAGGED.exec(paths[0] ?? "")?.[1] ?? 0);
