// The menu of the drawer's branch: the branches and the other checkouts of the repository, and what is done in one.

import { CommandPalette, PaletteState } from "deckhand-ui";
import { command, setUi, toast } from "deckhand";
import { store } from "../../lib/store.js";
import { age, branchesOf } from "./git_model.js";
import { baseName, branchOf, checkoutState } from "./model.js";

/** gpui-shell takes 1024 keys of objects in one call; an item has up to six. */
const AT_ONCE = 150;
/** So many branches are listed, the newest first; and so many of them at the top, over what else there is. */
const BRANCHES_MAX = 2000;
const NEWEST = 5;
const HARNESSES = { pi: "pi", claude: "Claude Code", codex: "Codex", agy: "Antigravity", copilot: "Copilot" };

/** @typedef {{ id: string, label: string, section: string, detail?: string, disabled?: boolean, on: (cx: any) => void }} Item */

export class Checkouts {
  /** In the view's `init`. @param {(request: any) => Promise<any>} send @param {import("./git.js").Git} git */
  constructor(send, git) {
    this.send = send;
    this.git = git;
    this.menu = PaletteState.new("Go to a branch or a checkout, or do something here");
    /** What is done in a checkout that is not the one shown: a menu of its own, as the first closes. */
    this.more = PaletteState.new();
    /** @type {Item[]} */
    this.items = [];
    /** @type {Item[]} */
    this.actions = [];
    /** Which opening of the menu this is: a list that comes after another, or after `leave`, opens none. */
    this.gen = 0;
    /** Git's list of the branches, while it is waited for. */
    this.listing = null;
  }

  /** The drawer closed, or shows another checkout. */
  leave() {
    this.gen++;
    this.listing?.stop();
    this.listing = null;
  }

  /** The core's list; while its Files tab was never on it has none, and is asked. So it is for a folder that was asked for by its path and is not in it. */
  async list(root) {
    const { files, ui } = store.getState();
    const known = files?.worktrees ?? [];
    if (known.length > 0 && !ui.ide_root) return { trees: known, switchable: files.worktree_switchable !== false };
    if (known.some((tree) => tree.path === root)) return { trees: known.map((tree) => ({ ...tree, current: tree.path === root })), switchable: files.worktree_switchable !== false };
    const { ok, data } = await command({ type: "list_worktrees", path: root });
    return { trees: ok ? (data?.worktrees ?? []).map((tree) => ({ ...tree, current: tree.path === root })) : [], switchable: Boolean(ui.ide_root) || files?.worktree_switchable !== false };
  }

  /** Shows another checkout. One of the session on screen is the core's to remember; of another project's only this drawer knows. */
  async switchTo(path) {
    const { files, ui } = store.getState();
    if (ui.ide_root && !(files?.worktrees ?? []).some((tree) => tree.path === path)) return setUi({ ide_root: path });
    if ((await this.send({ type: "files_set_root", path })).ok) setUi({ ide_root: null });
  }

  async open(root, name) {
    this.leave();
    const { gen } = this;
    this.listing = this.git.look({ type: "git_branches", root });
    const [{ trees, switchable }, said, state] = await Promise.all([this.list(root), this.listing.next(), this.git.known()]);
    if (gen !== this.gen) return;
    this.listing = null;
    const here = trees.find((tree) => tree.current) ?? { path: root, branch: "", current: true };
    const others = trees.filter((tree) => !tree.current && !tree.bare);
    const { newest, own, rest } = this.branchItems(state, said ?? {}, `In ${here.branch || name}`);
    this.items = [
      ...newest,
      ...others.map((tree) => ({
        id: `switch:${tree.path}`,
        label: branchOf(tree),
        section: switchable ? "Other checkouts" : "Other checkouts (only a project at its repository's top folder goes to one)",
        detail: checkoutState(tree) || baseName(tree.path),
        disabled: !switchable || tree.missing === true,
        on: () => void this.switchTo(tree.path),
      })),
      ...own,
      ...this.actionsOf(here, `In ${here.branch || name}`),
      ...others.filter((tree) => !tree.missing).map((tree) => ({ id: `more:${tree.path}`, label: `${branchOf(tree)}…`, section: "In another checkout", detail: tree.path, on: () => this.ask(tree) })),
      ...rest,
    ];
    offer(this.menu, this.items);
  }

  /**
   * The newest branches, what is done with them, and the others.
   * @param {import("./git_model.js").GitState | null} state what all of it is about
   * @param {{ branches?: import("./git_model.js").Branch[], error?: string }} said @returns {{ newest: Item[], own: Item[], rest: Item[] }}
   */
  branchItems(state, { branches = [], error = "" }, section) {
    if (!state) return { newest: [], own: [], rest: [] };
    const { here, there, merged } = branchesOf(branches);
    const of = (id, title, list, on) => [
      ...list.slice(0, BRANCHES_MAX).map((one) => ({ id: `${id}:${one.ref}`, label: one.name, section: title, detail: `${age(one.at)} · ${one.subject}`, on: () => on(one) })),
      ...(list.length > BRANCHES_MAX ? [{ id: `${id}/more`, label: `${list.length - BRANCHES_MAX} older ones are not listed`, section: title, disabled: true, on() {} }] : []),
    ];
    const to = (one) => this.git.switchTo(state, one);
    return {
      newest: of("branch", "Switch to a branch", here.slice(0, NEWEST), to),
      own: [
        ...(error ? [{ id: "branch/error", label: "The branches could not be read", detail: error, section, disabled: true, on() {} }] : []),
        { id: "branch-new", label: "New branch…", section, on: () => this.git.startNew(state, branches) },
        ...(merged.length > 0 ? [{ id: "branch-delete", label: "Delete a merged branch…", section, on: () => this.git.offerMerged(state, merged) }] : []),
      ],
      rest: [...of("branch", "Older branches", here.slice(NEWEST), to), ...of("remote", "Branches of a remote", there, (one) => this.git.switchToRemote(state, one))],
    };
  }

  ask(tree) {
    this.actions = this.actionsOf(tree, `In ${branchOf(tree)}`);
    // once the menu this was chosen in is gone
    void Promise.resolve().then(() => offer(this.more, this.actions));
  }

  /** @returns {Item[]} */
  actionsOf({ path, branch }, section) {
    const { desk = {}, workspaces = {}, settings = {}, sessions = {}, files, ui } = store.getState();
    const isAway = (sessions.open ?? []).some((one) => one.id === desk.current_session && one.machine);
    const session = desk.home_open || isAway ? 0 : desk.current_session;
    // a folder asked for by its path is its own project's, not that of the session on screen
    const own = !ui.ide_root || (!isAway && (files?.worktrees ?? []).some((tree) => tree.path === path));
    const project_id = own ? desk.session_project || workspaces.selected : (workspaces.items ?? []).find((one) => [path, ui.ide_root].includes(one.cwd) && one.machine === 0)?.id;
    const copy = (text, what) => (cx) => {
      cx.write_to_clipboard(text);
      toast(`${what} copied`, "success");
    };
    const start = (harness) => (harness === "pi" ? { type: "worktree_session", project_id, path } : { type: "new_claude_session", project_id, cwd: path, ...(harness !== "claude" && { harness }) });
    return [
      { id: "terminal", label: "Open a terminal", section, disabled: !session, on: () => void this.send({ type: "new_shell_tab", session, cwd: path }) },
      { id: "changes", label: "Show the changes", section, disabled: !session, on: () => void this.send({ type: "changes_open", session, path }) },
      ...(settings.harnesses ?? []).filter(({ id, installed }) => project_id && installed && HARNESSES[id]).map(({ id }) => ({ id: `session:${id}`, label: `New ${HARNESSES[id]} session`, section, on: () => void this.send(start(id)) })),
      { id: "reveal", label: "Reveal in Finder", section, on: () => void this.send({ type: "reveal_in_finder", path }) },
      { id: "copy-path", label: "Copy path", section, on: copy(path, "Path") },
      ...(branch ? [{ id: "copy-branch", label: "Copy branch name", section, on: copy(branch, "Branch name") }] : []),
    ];
  }

  render() {
    const run = (items) => (id, cx) => void items().find((one) => one.id === id && !one.disabled)?.on(cx);
    return [CommandPalette.new(this.menu).on_run(run(() => this.items)), CommandPalette.new(this.more).on_run(run(() => this.actions))];
  }
}

/** Opens a palette with these. @param {Item[]} items */
export function offer(palette, items) {
  palette.set_items([]);
  const plain = items.map(({ on, detail, disabled, ...item }) => ({ ...item, ...(detail && { detail }), ...(disabled && { disabled }) }));
  for (let i = 0; i < plain.length; i += AT_ONCE) palette.append(plain.slice(i, i + AT_ONCE));
  palette.open();
}
