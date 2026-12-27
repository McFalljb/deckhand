// What the IDE drawer works out from the core's views before it draws: no elements and no commands.

/** @import { DeckhandState } from "../../lib/store.js" */
/** @import { ChangeRow, WorktreeRow } from "../../lib/protocol.gen.js" */

/**
 * `ui.ide_tab` of each tab. The Explorer has another name too, "explorer": with that one the overlays turn
 * the core's Files tab on, which shows the project's files in the place of the session on screen.
 */
export const TABS = ["tree", "changes", "history", "search"];

export const baseName = (path) => path.replace(/[/\\]+$/, "").split(/[/\\]/).pop();

export const folderOf = (path) => path.slice(0, Math.max(path.lastIndexOf("/"), 0));

/** Why a path that was typed cannot be one inside its folder; `""` when it can. The core checks the rest. */
export function pathProblem(path) {
  if (path.startsWith("/")) return "Give it from the folder, without a / at the start.";
  return path.split("/").some((part) => part === "" || part === "." || part === "..") || /[\x00-\x1f]/.test(path) ? "That is not a path in this folder." : "";
}

const NOWHERE = Object.freeze({ root: "", name: "", branch: "" });

/** @param {DeckhandState} s */
export const sessionOn = ({ views: { desk, atlas } }) => desk?.atlas_open ? atlas?.session : desk?.session;

/** @param {DeckhandState} state */
export const frontOf = (state) => state.views.desk?.tab ?? state.views.sessions?.[sessionOn(state)]?.active;

/** @param {DeckhandState} state */
export function fileTab(state) {
  const tab = state.views.tabs?.[frontOf(state)];
  const shown = tab?.shows;
  if (shown?.kind === "doc" && (shown.view === "editor" || shown.view === "page") && !tab.tab.includes("@")) return { tab: tab.tab, view: shown.view, path: shown.path };
}

/** @param {DeckhandState} state */
export function sessionHere(state) {
  const id = sessionOn(state);
  return Boolean(id && !id.includes("@") && !state.views.desk?.atlas_open && id !== state.views.atlas?.session);
}

/** A local Files session first, then the session last used in this folder. @param {DeckhandState} state */
export function sessionFor({ ui, views: { desk, projects, sessions, atlas } }, root) {
  const project = ui.ide_root ? Object.values(projects ?? {}).find((one) => !one.project.includes("@") && one.folder === root)?.project : desk?.project;
  const those = Object.values(sessions ?? {}).filter((one) => one.session !== atlas?.session && !one.session.includes("@") && (one.folder === root || (!one.main && project && one.project === project)));
  return those.sort((a, b) => Number(!b.main) - Number(!a.main) || (b.used ?? 0) - (a.used ?? 0))[0]?.session;
}

/** Never treat a remote path or the project behind Atlas as a local checkout. @param {DeckhandState} state */
export function checkout(state) {
  const { ui, views: { file_tree: files, desk, sessions, projects, atlas } } = state;
  if (!ui.ide_root && (desk?.atlas_open || atlas?.open || (desk?.session && !sessionHere(state)))) return NOWHERE;
  const session = sessions?.[desk?.session];
  const id = session?.project ?? desk?.project;
  if (!ui.ide_root && id?.includes("@")) return NOWHERE;
  const project = ui.ide_root ? Object.values(projects ?? {}).find((one) => !one.project.includes("@") && one.folder === ui.ide_root) : projects?.[id];
  const root = ui.ide_root ? String(ui.ide_root) : files?.root || session?.folder || project?.folder || "";
  const tree = files?.checkouts.find((one) => one.path === root);
  return { root, name: root ? baseName(root) : "", branch: tree ? branchOf(tree) : withinDir(root, project?.folder) ? project.branch || "" : "" };
}

/** @param {WorktreeRow} tree */
export const branchOf = (tree) => tree.git?.branch || "Detached HEAD";

/** @param {WorktreeRow} tree */
export const checkoutState = ({ git, work, main }) =>
  [main && "main checkout", git?.missing && "missing", git?.forgettable && "prunable", work?.ahead > 0 && `↑${work.ahead}`, work?.behind > 0 && `↓${work.behind}`, work?.changed > 0 && `${work.changed} changed`, work?.merged && "merged", git?.locked && "locked"].filter(Boolean).join(" · ");

/** @param {DeckhandState} s */
export function changesTabs(s) {
  return Object.values(s.views.tabs ?? {}).flatMap(({ tab, shows }) => shows.kind === "changes" && !tab.includes("@") ? [{ tab, root: shows.root }] : []);
}

/** @param {DeckhandState} s */
export function changesFront(s) {
  const tab = s.views.tabs?.[frontOf(s)];
  return tab?.shows.kind === "changes" && !tab.tab.includes("@") ? tab.tab : undefined;
}

/** Whether a folder is `root` or in it, as the core's `within_dir` has it. */
export const withinDir = (path, root) => Boolean(root) && (path === root || path.startsWith(`${root}/`));

/**
 * The top folder of the git checkout a project's folder is in: the paths of its changes start there. Of
 * those the core names it is the deepest, as one may be inside another (a worktree, a submodule). `""`:
 * none is known.
 */
export function repoRoot(root, files, tabs = []) {
  const known = [...tabs.map((one) => one.root), ...(files?.checkouts ?? []).map((one) => one.path)];
  return known.filter((one) => one && withinDir(root, one)).reduce((best, one) => (one.length > best.length ? one : best), "");
}

/** A row's icon, by what the file is. */
export function fileIcon({ name, dir, expanded }) {
  if (dir) return expanded ? "folder-open" : "folder";
  const extension = name.includes(".") ? name.split(".").pop().toLowerCase() : "";
  if (["md", "mdx", "txt", "rst"].includes(extension)) return "file-text";
  if (["json", "toml", "yaml", "yml", "lock", "ini"].includes(extension)) return "settings-2";
  if (["png", "jpg", "jpeg", "gif", "webp", "bmp", "svg", "ico"].includes(extension)) return "palette";
  if (["sh", "bash", "zsh", "fish"].includes(extension)) return "terminal";
  return "file";
}

/** A status of the core's as git's letter, and its colour. @type {Record<string, ["success" | "warning" | "danger" | "info" | "neutral", string]>} */
const STATUS = { modified: ["warning", "M"], added: ["success", "A"], deleted: ["danger", "D"], renamed: ["info", "R"], conflicted: ["danger", "U"], untracked: ["neutral", "?"] };
export const statusBadge = (status) => STATUS[status] ?? STATUS.modified;

/** The same on a file's name in the tree, where a new file stands out; nothing for one that is as it was. @returns {["success" | "warning" | "danger" | "info" | "", string]} */
export function statusMark(status) {
  if (!status || status === "folder") return [status ? "warning" : "", ""];
  const [tone, letter] = statusBadge(status);
  return [tone === "neutral" ? "success" : tone, letter];
}

/** A partly staged file has a row in both halves. @param {ChangeRow} row */
const change = ({ file, staged, ...row }) => ({ ...row, path: file.path, status: file.state, untracked: file.state === "untracked", staged: row.scope === "uncommitted" && staged !== "none", unstaged: staged !== "all" && row.scope === "uncommitted" });

/** @param {ChangeRow[]} files */
export const uncommitted = (files) => files.filter((file) => file.scope === "uncommitted").map(change);

/** @param {ChangeRow[]} files */
export const committed = (files) => files.filter((file) => file.scope === "committed").map(change);

/** The groups of the Changes tab, in order. A partly staged file is in two. @param {ReturnType<typeof change>[]} files */
export const changeGroups = (files) => [
  { id: "staged", title: "Staged", files: files.filter((file) => file.staged) },
  { id: "unstaged", title: "Unstaged", files: files.filter((file) => file.unstaged && !file.untracked) },
  { id: "untracked", title: "Untracked", files: files.filter((file) => file.untracked && !file.staged) },
  { id: "committed", title: "Committed", files: files.filter((file) => file.scope === "committed") },
];

/** Whether a file is staged with all the others of its group: a conflict is settled first, and what may be a secret is staged on purpose. */
export const stagedWithAll = (file) => file.status !== "conflicted" && !file.credential;

/** Those groups as one list, top to bottom: each file with its group, which half of it that is, and its place. @param {ReturnType<typeof change>[]} files */
export const changeRows = (files) =>
  changeGroups(files)
    .flatMap((group) => group.files.map((file) => ({ file, group: group.id, staged: group.id === "staged" })))
    .map((row, index) => ({ ...row, index }));

/** The row of a change; the file's other half once that one is staged, or no longer is. */
export function findChange(rows, change) {
  const halves = rows.filter((row) => row.file.path === change?.path && row.file.scope === change.scope);
  return halves.find((row) => row.staged === change.staged) ?? halves[0];
}

/**
 * The changed file to open in a folder: `path`, or another when that one cannot be. `""`: none can, as
 * they are deleted, hold credentials or are no text. `top`: the folder their paths start at. The core
 * opens none outside `root` (which may be a link: then `top`, its real name, is not around it).
 */
export function fileToOpen(files, path, root, top) {
  const at = (file) => `${top || root}/${file.path}`;
  const those = files.filter((file) => file.status !== "deleted" && !file.credential && !file.binary && !file.path.endsWith("/") && (!withinDir(root, top) || withinDir(at(file), root)));
  const file = those.find((one) => one.path === path) ?? those[0];
  return file ? at(file) : "";
}

/** A file's status by its path from the checkout; a folder has its own when something in it changed. */
export function statusByPath(/** @type {ChangeRow[]} */ files) {
  const found = new Map();
  for (const { file } of files) {
    const parts = file.path.replace(/\/$/, "").split("/");
    for (let i = 1; i < parts.length; i++) found.set(parts.slice(0, i).join("/"), "folder");
    found.set(parts.join("/"), file.state);
  }
  return found;
}
