// The menu of the drawer's branch: the other checkouts of the repository, and what is done in one.

import { CommandPalette, PaletteState } from "deckhand-ui";
import { command, toast } from "deckhand";
import { store } from "../../lib/store.js";
import { baseName, branchOf, checkoutState } from "./model.js";

const HARNESSES = { pi: "pi", claude: "Claude Code", codex: "Codex", agy: "Antigravity", copilot: "Copilot" };

/** @typedef {{ id: string, label: string, section: string, detail?: string, disabled?: boolean, on: (cx: any) => void }} Item */

export class Checkouts {
  /** In the view's `init`. @param {(request: any) => Promise<any>} send */
  constructor(send) {
    this.send = send;
    this.menu = PaletteState.new();
    /** What is done in a checkout that is not the one shown: a menu of its own, as the first closes. */
    this.more = PaletteState.new();
    /** @type {Item[]} */
    this.items = [];
    /** @type {Item[]} */
    this.actions = [];
  }

  /** The core's list; while its Files tab was never on it has none, and is asked. */
  async list(root) {
    const { files } = store.getState();
    if (files?.worktrees?.length > 0) return { trees: files.worktrees, switchable: files.worktree_switchable !== false };
    const { ok, data } = await command({ type: "list_worktrees", path: root });
    return { trees: ok ? (data?.worktrees ?? []).map((tree) => ({ ...tree, current: tree.path === root })) : [], switchable: files?.worktree_switchable !== false };
  }

  async open(root, name) {
    const { trees, switchable } = await this.list(root);
    const here = trees.find((tree) => tree.current) ?? { path: root, branch: "", current: true };
    const others = trees.filter((tree) => !tree.current && !tree.bare);
    this.items = [
      ...others.map((tree) => ({
        id: `switch:${tree.path}`,
        label: branchOf(tree),
        section: switchable ? "Switch to" : "Switch to (only a project at its repository's top folder can)",
        detail: checkoutState(tree) || baseName(tree.path),
        disabled: !switchable || tree.missing === true,
        on: () => void this.send({ type: "files_set_root", path: tree.path }),
      })),
      ...this.actionsOf(here, `In ${here.branch || name}`),
      ...others.filter((tree) => !tree.missing).map((tree) => ({ id: `more:${tree.path}`, label: `${branchOf(tree)}…`, section: "In another checkout", detail: tree.path, on: () => this.ask(tree) })),
    ];
    offer(this.menu, this.items);
  }

  ask(tree) {
    this.actions = this.actionsOf(tree, `In ${branchOf(tree)}`);
    // once the menu this was chosen in is gone
    void Promise.resolve().then(() => offer(this.more, this.actions));
  }

  /** @returns {Item[]} */
  actionsOf({ path, branch }, section) {
    const { desk = {}, workspaces = {}, settings = {} } = store.getState();
    const session = desk.home_open ? 0 : desk.current_session;
    const project_id = desk.session_project || workspaces.selected;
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

function offer(palette, items) {
  palette.set_items(items.map(({ on, detail, disabled, ...item }) => ({ ...item, ...(detail && { detail }), ...(disabled && { disabled }) })));
  palette.open();
}
