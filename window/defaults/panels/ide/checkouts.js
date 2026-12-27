// The menu of the drawer's branch: the branches and the other checkouts of the repository, and what is done in one.

import { CommandPalette, PaletteState } from "deckhand-ui";
import { setUi, store, toast } from "deckhand";
import { went } from "../settings/model.js";
import { ask, can } from "./send.js";
import { age, branchesOf } from "./git_model.js";
import { baseName, branchOf, checkoutState, sessionHere, sessionOn } from "./model.js";

/** gpui-shell takes 1024 keys of objects in one call; an item has up to six. */
const AT_ONCE = 150;
/** So many branches are listed, the newest first; and so many of them at the top, over what else there is. */
const BRANCHES_MAX = 2000;
const NEWEST = 5;
/** @typedef {{ id: string, label: string, section: string, detail?: string, disabled?: boolean, on: (cx: import("gpui-kit").Context) => void }} Item */

export class Checkouts {
  /** In the view's `init`. @param {typeof import("./send.js").send} send @param {import("./git.js").Git} git */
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
    const { views: { file_tree }, ui } = store.getState();
    const known = file_tree?.checkouts ?? [];
    const current = (/** @type {import("../../lib/protocol.gen.js").WorktreeRow} */ tree) => ({ ...tree, current: tree.path === root });
    if (known.length && (!ui.ide_root || known.some((tree) => tree.path === root))) return { trees: known.map(current), switchable: known.some((tree) => tree.path === root) && can("file_tree.set_root") };
    const ended = await ask({ type: "worktree.list", path: root });
    return { trees: ended.end === "ok" ? ended.reply.worktrees.map(current) : [], switchable: Boolean(ui.ide_root) || can("file_tree.set_root") };
  }

  /** Shows another checkout. One of the session on screen is the core's to remember; of another project's only this drawer knows. */
  async switchTo(path) {
    const { views: { file_tree }, ui } = store.getState();
    if (ui.ide_root && !(file_tree?.checkouts ?? []).some((tree) => tree.path === path)) return setUi({ ide_root: path });
    if (went(await this.send({ type: "file_tree.set_root", path }))) setUi({ ide_root: null });
  }

  async open(root, name) {
    this.leave();
    const { gen } = this;
    this.listing = this.git.look({ type: "git_branches", root });
    const [{ trees, switchable }, said, state] = await Promise.all([this.list(root), this.listing.next(), this.git.known()]);
    if (gen !== this.gen) return;
    this.listing = null;
    const here = trees.find((tree) => tree.current) ?? { path: root, main: true, can_remove: false, git: undefined };
    const others = trees.filter((tree) => !tree.current && !tree.git?.bare);
    const { newest, own, rest } = this.branchItems(state, said ?? {}, `In ${here.git?.branch || name}`);
    this.items = [
      ...newest,
      ...others.map((tree) => ({
        id: `switch:${tree.path}`,
        label: branchOf(tree),
        section: switchable ? "Other checkouts" : "Other checkouts (only a project at its repository's top folder goes to one)",
        detail: checkoutState(tree) || baseName(tree.path),
        disabled: !switchable || tree.git?.missing === true,
        on: () => void this.switchTo(tree.path),
      })),
      ...own,
      ...this.actionsOf(here, `In ${here.git?.branch || name}`),
      ...others.filter((tree) => !tree.git?.missing).map((tree) => ({ id: `more:${tree.path}`, label: `${branchOf(tree)}…`, section: "In another checkout", detail: tree.path, on: () => this.ask(tree) })),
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

  /** @param {import("../../lib/protocol.gen.js").WorktreeRow} tree @returns {Item[]} */
  actionsOf({ path, git }, section) {
    const state = store.getState();
    const { views: { desk, projects, sessions, start, file_tree }, ui } = state;
    const session = sessionHere(state) ? sessionOn(state) : undefined;
    const own = !ui.ide_root || (session && file_tree?.checkouts.some((tree) => tree.path === path));
    const project = own ? sessions?.[session]?.project ?? desk?.project : Object.values(projects ?? {}).find((one) => [path, ui.ide_root].includes(one.folder) && !one.project.includes("@"))?.project;
    const choices = start?.projects.find((one) => one.project === project)?.rows ?? start?.everywhere ?? [];
    const branch = git?.branch;
    const copy = (text, what) => (cx) => {
      cx.write_to_clipboard(text);
      toast(`${what} copied`, "success");
    };
    return [
      { id: "terminal", label: "Open a terminal", section, disabled: !session || !can("shell.open"), on: () => void this.send({ type: "shell.open", session, folder: path }) },
      { id: "changes", label: "Show the changes", section, disabled: !session || !can("changes.open"), on: () => void this.send({ type: "changes.open", session, path }) },
      ...choices.filter(({ state }) => project && !project.includes("@") && state === "ready").map(({ harness: id, name }) => ({ id: `session:${id}`, label: `New ${name} session`, section, disabled: !can("worktree.session"), on: () => void this.send({ type: "worktree.session", project, path, harness: id }) })),
      { id: "reveal", label: "Reveal in Finder", section, disabled: !can("file.reveal_outside"), on: () => void this.send({ type: "file.reveal_outside", path }) },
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
