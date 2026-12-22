// What the IDE drawer works out from the core's views before it draws: no elements and no commands.

/**
 * `ui.ide_tab` of each tab. The Explorer has another name too, "explorer": with that one the overlays turn
 * the core's Files tab on, which shows the project's files in the place of the session on screen.
 */
export const TABS = ["tree", "changes", "search"];

export const baseName = (path) => path.replace(/[/\\]+$/, "").split(/[/\\]/).pop();

export const folderOf = (path) => path.slice(0, path.lastIndexOf("/"));

/** Why a path that was typed cannot be one inside its folder; `""` when it can. The core checks the rest. */
export function pathProblem(path) {
  if (path.startsWith("/")) return "Give it from the folder, without a / at the start.";
  return path.split("/").some((part) => part === "" || part === "." || part === "..") || /[\x00-\x1f]/.test(path) ? "That is not a path in this folder." : "";
}

const NOWHERE = Object.freeze({ root: "", name: "", branch: "" });

/** The session on screen, Atlas's too; 0: none. @param {any} state */
export const sessionOn = ({ desk, sessions }) => (desk?.home_open ? sessions?.home : desk?.current_session) ?? 0;

/** Whether a session of this Mac's is on screen: the core puts a tab in no other. @param {any} state */
export const sessionHere = (state) => sessionOn(state) !== 0 && !(state.sessions?.open ?? []).find((one) => one.id === sessionOn(state))?.machine;

/**
 * An open session of this Mac's that is for a folder: the core's Files session, which it opens files in
 * too, else the agent's that was seen last. 0: there is none that is known.
 * @param {any} state
 */
export function sessionFor({ ui = {}, desk = {}, workspaces = {}, sessions = {} }, root) {
  const project = (workspaces.items ?? []).find((one) => one.machine === 0 && (ui.ide_root ? one.cwd === root : one.id === (desk.session_project || workspaces.selected)))?.id;
  const isFiles = (one) => one.agent === "files";
  const those = (sessions.open ?? []).filter((one) => !one.home && !one.machine && (one.cwd === root || (isFiles(one) && project && one.project === project)));
  return those.sort((a, b) => Number(isFiles(b)) - Number(isFiles(a)) || (b.shown_at ?? 0) - (a.shown_at ?? 0))[0]?.id ?? 0;
}

/** Whether what is on screen has no files here: Atlas, or a session of another machine. The project the core names then is an unrelated one. @param {any} state */
function isElsewhere(state) {
  const session = (state.sessions?.open ?? []).find((one) => one.id === sessionOn(state));
  return state.atlas?.open === true || state.desk?.home_open === true || Boolean(session?.home || session?.machine);
}

/**
 * The checkout on screen: its folder, its name and its branch. `ui.ide_root` is a folder that was asked
 * for by its path, whatever session is on. The core names the session's whole only while its Explorer or
 * its palette is on; its list of worktrees, the session and its project say it otherwise.
 */
export function checkout(state) {
  const { ui = {}, files = {}, desk = {}, workspaces = {}, sessions = {} } = state;
  if (ui.ide_root) {
    const root = String(ui.ide_root);
    const tree = (files.worktrees ?? []).find((one) => one.path === root);
    const project = (workspaces.items ?? []).find((one) => one.cwd === root && one.machine === 0);
    return { root, name: baseName(root), branch: tree ? branchOf(tree) : project?.branch || "" };
  }
  if (isElsewhere(state)) return NOWHERE;
  const worktree = (files.worktrees ?? []).find((one) => one.current);
  const project = (workspaces.items ?? []).find((one) => one.id === (desk.session_project || workspaces.selected) && one.machine === 0);
  // a session may be in a folder of its own (`uv_files_base`, src/core/ui_view_files.odin)
  const session = (sessions.open ?? []).find((one) => one.id === desk.current_session && !one.home && !one.machine);
  const root = files.root || worktree?.path || desk.workspace_path || session?.cwd || project?.cwd || "";
  return { root, name: root ? baseName(root) : "", branch: worktree ? branchOf(worktree) : files.branch || project?.branch || "" };
}

/** What a checkout is called: by its branch. */
export const branchOf = (tree) => tree.branch || "Detached HEAD";

/** How a checkout is, in a few words. */
export const checkoutState = ({ missing, prunable, ahead, behind, dirty, merged, locked, main }) =>
  [main && "main checkout", missing && "missing", prunable && "prunable", ahead > 0 && `↑${ahead}`, behind > 0 && `↓${behind}`, dirty > 0 && `${dirty} changed`, merged && "merged", locked && "locked"].filter(Boolean).join(" · ");

/** Whether a folder is `root` or in it, as the core's `within_dir` has it. */
export const withinDir = (path, root) => Boolean(root) && (path === root || path.startsWith(`${root}/`));

/**
 * The top folder of the git checkout a project's folder is in: the paths of its changes start there. Of
 * those the core names it is the deepest, as one may be inside another (a worktree, a submodule). `""`:
 * none is known.
 */
export function repoRoot(root, files) {
  const { changes = {}, worktrees = [] } = files ?? {};
  const known = [changes.root, ...(changes.repos ?? []).map((one) => one.root), ...worktrees.map((one) => one.path)];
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
const STATUS = { M: ["warning", "M"], A: ["success", "A"], D: ["danger", "D"], R: ["info", "R"], U: ["danger", "U"], untracked: ["neutral", "?"] };
export const statusBadge = (status) => STATUS[status] ?? STATUS.M;

/** The same on a file's name in the tree, where a new file stands out; nothing for one that is as it was. @returns {["success" | "warning" | "danger" | "info" | "", string]} */
export function statusMark(status) {
  if (!status || status === "folder") return [status ? "warning" : "", ""];
  const [tone, letter] = statusBadge(status);
  return [tone === "neutral" ? "success" : tone, letter];
}

/** One changed file, of the view (`files.changes.files`) or of `changes_list`, which name some fields differently. */
const change = (file) => {
  const untracked = file.status === "untracked";
  const listed = typeof file.staged === "string";
  return {
    ...file,
    staged: listed ? file.staged !== "none" : file.staged === true,
    unstaged: listed ? file.staged !== "all" : file.unstaged === true,
    untracked,
    // -1: git did not say
    added: file.additions ?? file.added ?? -1,
    removed: file.deletions ?? file.removed ?? -1,
  };
};

export const uncommitted = (files) => (files ?? []).filter((file) => file.scope === "uncommitted").map(change);

/** The files the branch's own commits changed, against the default branch. */
export const committed = (files) => (files ?? []).filter((file) => file.scope === "committed").map(change);

/** The groups of the Changes tab, in order. A partly staged file is in two. */
export const changeGroups = (files) => [
  { id: "staged", title: "Staged", files: files.filter((file) => file.staged) },
  { id: "unstaged", title: "Unstaged", files: files.filter((file) => file.unstaged && !file.untracked) },
  { id: "untracked", title: "Untracked", files: files.filter((file) => file.untracked && !file.staged) },
  { id: "committed", title: "Committed", files: files.filter((file) => file.scope === "committed") },
];

/** Whether a file is staged with all the others of its group: a conflict is settled first, and what may be a secret is staged on purpose. */
export const stagedWithAll = (file) => file.status !== "U" && !file.credential;

/** Those groups as one list, top to bottom: each file with its group, which half of it that is, and its place. */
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
  const those = files.filter((file) => file.status !== "D" && !file.credential && !file.binary && !file.path.endsWith("/") && (!withinDir(root, top) || withinDir(at(file), root)));
  const file = those.find((one) => one.path === path) ?? those[0];
  return file ? at(file) : "";
}

/** A file's status by its path from the checkout; a folder has its own when something in it changed. */
export function statusByPath(files) {
  const found = new Map();
  for (const file of files) {
    const parts = file.path.replace(/\/$/, "").split("/");
    for (let i = 1; i < parts.length; i++) found.set(parts.slice(0, i).join("/"), "folder");
    found.set(parts.join("/"), file.status);
  }
  return found;
}

// ---- search ----
//
// The core's `search_project` finds a literal text, as it is written, in at most 200 lines. A glob and a
// regular expression narrow what it found.

/** `src/**`, `*.rs, *.toml`: whether a path matches one of them. A glob without a slash is for the name alone. */
export function globMatcher(globs) {
  const tests = globs.split(",").map((glob) => glob.trim()).filter(Boolean).map((glob) => {
    const source = glob.replace(/\*\*\/|\*\*|\*|\?|[.+^${}()|[\]\\]/g, (part) => ({ "**/": "(?:.*/)?", "**": ".*", "*": "[^/]*", "?": "[^/]" })[part] ?? `\\${part}`);
    const test = new RegExp(`^${source}$`);
    return (path) => test.test(glob.includes("/") ? path : baseName(path));
  });
  return (path) => tests.length === 0 || tests.some((test) => test(path));
}

/** The longest text every match of a regular expression has to hold; `""` when there is none to be sure of. */
export function literalOf(pattern) {
  let best = "";
  let run = "";
  let depth = 0;
  const end = () => {
    if (run.length > best.length) best = run;
    run = "";
  };
  // (an escape is one token with all that belongs to it: the `41` of `\x41` is no text)
  for (const [token] of pattern.matchAll(/\\(?:x[\da-fA-F]{2}|u[\da-fA-F]{4}|u\{[^}]*\}|[pP]\{[^}]*\}|k<[^>]*>|c[a-zA-Z]|\d+|.)|\[(?:\\.|[^\]\\])*\]|\{\d+(?:,\d*)?\}|[^]/g)) {
    if (token === "|" && depth === 0) return "";
    if (token === "(" || token === ")") {
      end();
      depth += token === "(" ? 1 : -1;
    } else if (/^[*?{]./.test(token) || token === "*" || token === "?") {
      run = run.slice(0, -1); // the one before it may not be there
      end();
    } else if (/^\\\W$/.test(token) || (token.length === 1 && !/[.^$+]/.test(token))) {
      if (depth === 0) run += token.slice(-1);
    } else end();
  }
  end();
  return best;
}

/** What to ask the core for, how to narrow what it finds, and what is wrong with the words. */
export function searchPlan(text, { regex, glob }) {
  const inPath = globMatcher(glob);
  if (!regex) return { ask: text, error: "", keeps: (hit, rel) => inPath(rel) };
  try {
    const test = new RegExp(text);
    const ask = literalOf(text);
    return { ask, error: text && !ask ? "Add some plain text that every match holds." : "", keeps: (hit, rel) => test.test(hit.text) && inPath(rel) };
  } catch {
    return { ask: "", error: "That is not a regular expression.", keeps: () => false };
  }
}

/** The core's hits by file, in the order it found them, with paths from the checkout. */
export function hitsByFile(hits, root, keeps) {
  const files = new Map();
  for (const hit of hits) {
    const rel = hit.path.startsWith(`${root}/`) ? hit.path.slice(root.length + 1) : hit.path;
    if (!keeps(hit, rel)) continue;
    if (!files.has(hit.path)) files.set(hit.path, { path: hit.path, rel, hits: [] });
    files.get(hit.path).hits.push(hit);
  }
  return [...files.values()];
}

/** A line as a narrow list shows it: from a little before the match, which is otherwise out of sight. */
export function excerpt(line, text) {
  const trimmed = line.trim();
  const at = text ? trimmed.indexOf(text) : -1;
  return at > 24 ? `…${trimmed.slice(at - 16)}` : trimmed;
}
