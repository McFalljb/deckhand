// The IDE drawer: the files of the checkout on screen, its changes, and a search through it. The core
// reads the files and runs git; this draws what it says and sends what the user asks for.
// `ui.ide_open` shows it (layouts/main.json), `ui.ide_tab` is its tab.

import { View, div } from "gpui-kit";
import {
  Badge, Button, Checkbox, Divider, EmptyState, HighlightedText, Icon, IconButton, Input, InputState, Panel, Row, ScrollArea, SearchInput, Section, Stack, Switch, Tabs, Text, TextArea,
  TextAreaState,
} from "deckhand-ui";
import { command, setUi, toast, watch } from "deckhand";
import { shallow, store } from "../../lib/store.js";
import { Checkouts } from "./checkouts.js";
import {
  TABS, baseName, changeGroups, changeRows, checkout, committed, excerpt, fileIcon, fileToOpen, findChange, folderOf, hitsByFile, pathProblem, repoRoot, searchPlan, sessionFor, sessionHere, sessionOn,
  stagedWithAll, statusBadge, statusByPath, uncommitted,
} from "./model.js";
import { Tree } from "./tree.js";

/** How often git's word is asked for while no Changes tab has the core say it by itself. */
const ASK_EVERY = 4000;
/** After the last key, before a search or a filter goes to the core. */
const TYPING = 180;
/** What the field in the Explorer is for: its icon, its words, what it does and its command. */
const NAMING = {
  file: { icon: "file", label: "New file", verb: "Create" },
  folder: { icon: "folder", label: "New folder", verb: "Create" },
  rename: { icon: "pencil", label: "Rename or move", verb: "Rename" },
};
/** As wide as the widest of git's letters: the names under each other start at one place. */
const LETTER = 22;
/** As high as a row with buttons in it. */
const CHANGE_ROW = 28;
/** So many of the files a branch changed are listed. */
const COMMITTED_MAX = 300;
/** The core takes a filter of this many bytes. */
const FILTER_MAX = 200;
/** No change was chosen: the arrow keys start at the top. */
const NONE_CHOSEN = Object.freeze({ path: "", scope: "uncommitted", staged: false, index: 0 });

/**
 * Sends a command and says why when the core refuses it. What the core wants confirmed it asks itself.
 * The types are of the last released commands; docs/PROTOCOL.md has those since (`explorer_page`,
 * `changes_select`, `search_project`).
 * A handler that calls this answers nothing (`void`): the window refuses a promise from one.
 * @param {{ type: string; [argument: string]: unknown }} request
 */
async function send(request) {
  const result = await command(/** @type {any} */ (request));
  if (!result.ok && !result.needs_confirmation) toast(result.error || "The core refused it", "danger");
  return result;
}

const muted = (text) => Text.new(text).size("sm").ink("muted");
const note = (text) => muted(text).wrap();

export default class Ide extends View {
  init(_, cx) {
    this.cx = cx; // good across an `await`, which a handler's is not
    this.at = watch(checkout, shallow);
    this.tab = watch((s) => Math.max(0, TABS.indexOf(String(s.ui.ide_tab))));
    this.files = watch((s) => s.files);
    /** Whether the core streams the file tree of `at`: it does for its own Files tab only, of the project on screen. */
    this.streams = watch((s) => s.desk.left_tab === "files" && (!s.ui.ide_root || s.ui.ide_root === s.files?.root));
    this.tree = new Tree(cx);
    this.checkouts = new Checkouts(send);
    // Moves when the drawer opens and when its search is asked for again. The openings are counted here:
    // while it is closed nothing of it is drawn, so no draw sees that it was.
    let [open, times, shown, session, where] = [false, 0, "", sessionOn(store.getState()), ""];
    this.called = watch((s) => {
      const { ide_open, ide_root, ide_tab, ide_note } = s.ui;
      const { root } = checkout(s);
      const now = `${ide_open === true} ${root}`;
      if (now !== shown) this.checkouts.leave();
      const moved = sessionOn(s) !== session;
      [shown, session] = [now, sessionOn(s)];
      // (the session that a change is about to be shown in is no other)
      if (ide_root && (ide_open !== true || (moved && !this.opening))) this.letGo(ide_root, moved);
      if (ide_note && (ide_open !== true || ide_tab !== "changes" || moved || root !== where)) this.unsay(ide_note);
      if (root !== where) [this.choosing, this.chosen, where] = [null, NONE_CHOSEN, root];
      // a name is asked for in one checkout, while its drawer is open
      if (this.naming && (s.ui.ide_open !== true || this.naming.root !== root)) this.naming = null;
      if (s.ui.ide_open === true && !open) times++;
      open = s.ui.ide_open === true;
      return `${times} ${s.ui.ide_search_focus ?? 0}`;
    });

    this.filter = InputState.new("Filter files");
    this.filter.on("change", (_, cx) => this.typed(cx, "filter", () => this.sendFilter()));

    /** The new file, folder or name being written, of the checkout it was asked in: `{ op, base, from, root, sending }`. */
    this.naming = null;
    this.name = InputState.new("Path, such as src/main.rs");
    this.name.on("change", (_, cx) => cx.notify());
    this.name.on("submit", () => void this.finishNaming());
    this.unfolded = ""; // the path whose actions are shown
    this.acting = ""; // the path a copy or the Trash is at work on
    /** What went to the Trash last, and the id that brings it back: `{ id, path, root }`. */
    this.trashed = null;

    /** What `changes_list` last said of `this.at`: shown while the core does not stream it. `top`: where its paths start. */
    this.listed = { root: "", top: "", files: [], error: "", loading: false };
    this.asking = false;
    this.busy = ""; // the change git works on: "stage src/a.rs", "all unstaged", "commit"
    /** How far a whole group is, `{ done, of, stop }`, while it is staged or unstaged. */
    this.run = null;
    this.history = false; // whether what the branch committed is unfolded
    this.keys = cx.focus_handle(); // of the list of changes: its arrow keys
    /**
     * The change on its way to the big area: `{ path, scope, staged }`, and once the core took it, `before`: the
     * view of then. Each later one says itself which change is there. This and `chosen` are of the
     * checkout on screen, and go with it (`called`).
     */
    this.choosing = null;
    /** The one chosen last, and its place in the list: the arrow keys go on from it. */
    this.chosen = NONE_CHOSEN;
    /** The Changes tab that is being opened, `{ root, tab_id }`: all who need it wait for the one. */
    this.opening = null;
    this.message = TextAreaState.new("Commit message");
    this.message.on("change", (_, cx) => cx.notify());

    this.query = InputState.new("Search in project");
    this.query.on("change", (_, cx) => this.typed(cx, "search", () => this.search()));
    this.glob = InputState.new("Only files: src/**, *.rs");
    this.glob.on("change", (_, cx) => cx.notify());
    this.regex = false;
    this.asked = ""; // the text the core searches for now

    this.waiting = {};
    this.ask();
    cx.timer.every(ASK_EVERY, () => this.ask());
  }

  /**
   * The folder that was asked for by its path is shown until the drawer closes or another session comes
   * on screen. Not from within a selector: the watches after it would hear of the changes in the wrong order.
   */
  letGo(root, moved) {
    Promise.resolve().then(() => {
      const { ide_open, ide_root } = store.getState().ui;
      if (ide_root === root && (moved || ide_open !== true)) setUi({ ide_root: null });
    });
  }

  /** Takes back what the big area says of a folder without a session. As `letGo`: not from within a selector. */
  unsay(note) {
    Promise.resolve().then(() => store.getState().ui.ide_note === note && setUi({ ide_note: null }));
  }

  /** Runs `after` once the typing stops. */
  typed(cx, what, after) {
    this.waiting[what]?.cancel();
    this.waiting[what] = cx.timer.after(TYPING, after);
    cx.notify();
  }

  // ---- git ----

  /** Has git's word on the checkout read, while this shows it and no Changes tab streams it. `files`: its files too. */
  async ask(files = true) {
    const { root } = this.at.value;
    const { ide_open, ide_tab } = store.getState().ui;
    if (files && ide_open && !this.streams.value && !["changes", "search"].includes(String(ide_tab))) this.reread();
    if (this.asking || !ide_open || !root || ide_tab === "search" || this.streamed()) return;
    this.asking = true;
    // (a folder that is no repository is refused: that is not worth a message every time)
    const { ok, data, error = "" } = await command({ type: "changes_list", path: root });
    this.asking = false;
    const changed = ok ? data.files ?? [] : [];
    const listed = { root, top: ok ? data.root ?? "" : "", files: ok && data.loading && changed.length === 0 ? this.of(root) : changed, error: ok ? data.error ?? "" : error, loading: ok && data.loading === true };
    if (JSON.stringify(listed) !== JSON.stringify(this.listed)) {
      this.listed = listed;
      this.cx.notify();
    }
    this.again?.cancel();
    this.again = listed.loading ? this.cx.timer.after(400, () => void this.ask(false)) : undefined;
  }

  of(root) {
    return this.listed.root === root ? this.listed.files : [];
  }

  /** The git checkout `this.at` is in, which may be a folder above it. */
  repo() {
    return repoRoot(this.at.value.root, this.files.value);
  }

  /** The changes the core streams: those of the Changes tab in front, when it is this checkout's. */
  streamed() {
    const changes = this.files.value?.changes;
    return changes?.selected && changes.root && changes.root === this.repo() ? changes : null;
  }

  changes() {
    const streamed = this.streamed();
    const { root } = this.at.value;
    const said = streamed ?? (this.listed.root === root ? this.listed : { files: [], loading: true, error: "" });
    return { files: uncommitted(said.files), committed: committed(said.files), loading: said.loading === true, error: said.error ?? "" };
  }

  /** What the list shows, top to bottom: the branch's commits are folded at first. */
  listedChanges() {
    const { files, committed } = this.changes();
    return this.history ? [...files, ...committed.slice(0, COMMITTED_MAX)] : files;
  }

  /** This checkout's Changes tab, which every change is made through. `front`: it has to be the tab on screen. */
  async changesTab(front, path = "") {
    const { repos = [], selected } = this.files.value?.changes ?? {};
    const open = repos.find((repo) => repo.root === this.repo())?.tab_id;
    if (open && (!front || open === selected)) return open;
    const { root } = this.at.value;
    if (this.opening?.root !== root) {
      const opening = { root, tab_id: Promise.resolve(0) };
      this.opening = opening; // before anything is sent: what the core does of it is told at once
      opening.tab_id = this.openChanges(root, path);
      void opening.tab_id.finally(() => {
        if (this.opening === opening) this.opening = null;
      });
    }
    return this.opening.tab_id;
  }

  /** In the session on screen; without one of this Mac's there, in one that is for the folder. 0: it could not be. */
  async openChanges(root, path) {
    const state = store.getState();
    if (state.ui.ide_note) setUi({ ide_note: null });
    const session = sessionHere(state) ? 0 : sessionFor(state, root);
    const alone = !session && !sessionHere(state);
    if (alone && !(await this.makeSession(root, path))) return 0;
    if (this.at.value.root !== root) return 0;
    const { ok, created_id } = await send({ type: "changes_open", ...(session && { session }), path: root });
    if (alone && this.choosing) this.keys.focus(); // the file took the keyboard
    return ok ? created_id : 0;
  }

  /**
   * A folder that is only looked at has no session: the core makes it one when a file of it is opened. So a
   * changed one is, as if from the Explorer, and it stays open: a tab that is no preview takes the place of
   * none, and what the core answers may be one that was there. When no file can be, the big area says so.
   */
  async makeSession(root, path) {
    const { listed } = this;
    const file = fileToOpen(this.changes().files, path, root, listed.root === root ? listed.top : "");
    if (file && (await send({ type: "open_file", path: file })).ok) return true;
    const { ide_open, ide_tab } = store.getState().ui;
    if (ide_open && ide_tab === "changes" && this.at.value.root === root) {
      setUi({ ide_note: { title: `${baseName(root)} has no session yet`, text: "Changes are shown in a session. Open one of the folder's files in the Explorer, or start a session there." } });
    }
    return false;
  }

  /** Shows a change in the big area, and leaves the keyboard in the list. Of several asked for at once the last is shown. */
  async select({ file, staged, index }) {
    const { path, scope, status } = file;
    const mine = { path, scope, staged };
    this.choosing = mine;
    this.chosen = { ...mine, index };
    this.keys.focus();
    this.cx.notify();
    const tab_id = await this.changesTab(true, path);
    if (this.choosing !== mine) return;
    const taken = tab_id && (await send({ type: "changes_select", tab_id, path, scope, status, staged })).ok;
    if (this.choosing !== mine) return;
    this.choosing = taken ? { ...mine, before: this.files.value?.changes } : null;
    this.cx.notify();
  }

  /** Up, down, J and K go through the changes, Enter shows the one chosen last again, and Space stages it or takes it back. */
  changeKey({ keystroke }, cx) {
    if (keystroke === "cmd-enter") {
      cx.stop_propagation();
      return void this.commit();
    }
    const by = { up: -1, k: -1, down: 1, j: 1, enter: 0, space: 0 }[keystroke];
    // (Enter and Space on a button of a row are the button's)
    if (by === undefined || (by === 0 && !this.keys.is_focused())) return;
    cx.stop_propagation();
    if (keystroke === "space") void this.flip();
    else this.step(by);
  }

  /** The row of the change chosen last here, else of the one the core shows. */
  current(rows) {
    const shown = this.chosen.path === "" ? rows.find((row) => row.file.selected) : undefined;
    return findChange(rows, shown ? { path: shown.file.path, scope: shown.file.scope, staged: shown.file.showing_staged === true } : this.chosen);
  }

  /** Shows the change `by` places from it. */
  step(by) {
    const rows = changeRows(this.listedChanges());
    const at = this.current(rows);
    // one that is gone left its place to the next
    const to = at ? at.index + by : this.chosen.index;
    const row = rows[Math.min(Math.max(to, 0), rows.length - 1)];
    if (row && (row !== at || by === 0)) void this.select(row);
  }

  /** Stages the change chosen last, or unstages it, and goes on to the next of its group. */
  async flip() {
    const rows = changeRows(this.listedChanges());
    const at = this.current(rows);
    if (!at || at.group === "committed") return;
    const near = [rows[at.index + 1], rows[at.index - 1]].find((row) => row?.group === at.group);
    const { path, status } = at.file;
    const { root } = this.at.value;
    const verb = at.staged ? "unstage" : "stage";
    const done = await this.git(`${verb} ${at.group}:${status}:${path}`, { type: `changes_${verb}`, path, status });
    // (unless another was chosen meanwhile, or another checkout)
    if (done && near && this.at.value.root === root && ["", path].includes(this.chosen.path)) void this.select(near);
  }

  /** Stages all of a group, or unstages it, a file at a time as the core does it. Asked again, it stops. */
  async all({ id, files }) {
    if (this.run) this.run.stop = true;
    if (this.busy) return;
    const type = id === "staged" ? "changes_unstage" : "changes_stage";
    const taken = files.filter((file) => id === "staged" || stagedWithAll(file));
    const left = files.filter((file) => !taken.includes(file)).map((file) => baseName(file.path));
    const run = { done: 0, of: taken.length, stop: false };
    [this.busy, this.run] = [`all ${id}`, run];
    this.cx.notify();
    const tab_id = await this.changesTab(false);
    const refused = [];
    for (const { path, status } of tab_id ? taken : []) {
      if (run.stop) break;
      const { ok, error } = await command(/** @type {any} */ ({ type, tab_id, path, status }));
      if (!ok) refused.push(`${baseName(path)}: ${error || "the core refused it"}`);
      run.done++;
      this.cx.notify();
    }
    [this.busy, this.run] = ["", null];
    if (refused.length > 0) toast(refused.length === 1 ? refused[0] : `${refused[0]}, and ${refused.length - 1} more`, "danger");
    if (left.length > 0) toast(`Left out, stage by itself: ${left.slice(0, 3).join(", ")}${left.length > 3 ? ` and ${left.length - 3} more` : ""}`, "warning");
    this.cx.notify();
    this.ask();
  }

  /** Has git do one thing at a time; the answer comes when it is done. Whether it was. */
  async git(what, request) {
    if (this.busy) return false;
    this.busy = what;
    this.cx.notify();
    const tab_id = await this.changesTab(false, request.path);
    const done = tab_id ? (await send({ ...request, tab_id })).ok : false;
    this.busy = "";
    this.cx.notify();
    this.ask();
    return done;
  }

  /** Whether there is something to commit, and a message for it. */
  ready() {
    return this.busy === "" && this.message.value().trim() !== "" && this.changes().files.some((file) => file.staged);
  }

  /** A hook may refuse it: the message goes only when it is in. */
  async commit() {
    if (!this.ready()) return;
    if (await this.git("commit", { type: "changes_commit", message: this.message.value().trim() })) this.message.set_value("");
  }

  // ---- files ----

  sendFilter() {
    let text = this.filter.value().trim();
    while (new TextEncoder().encode(text).length > FILTER_MAX) text = text.slice(0, -1);
    if (this.streams.value) send({ type: "set_files_filter", text });
    else this.reread();
  }

  /** Opens or closes a folder of the tree on screen. */
  expand(path, expanded) {
    if (this.streams.value) send({ type: "files_expand", path, expanded });
    else this.tree.expand(path, expanded);
  }

  collapse() {
    if (this.streams.value) send({ type: "files_collapse_all", root: this.at.value.root });
    else this.tree.collapse();
  }

  open(path, line) {
    send(line ? { type: "open_file", path, line } : { type: "open_file", path, preview: true });
  }

  /** The files again: their page of the core, and git's word on them. */
  refresh() {
    if (this.streams.value) send({ type: "explorer_page", page: this.files.value?.page ?? 0 });
    this.ask();
  }

  /** Asks for a name, in the folder `base`; of a rename, for the path from the checkout. `folded`: the folder's rows are not shown yet. */
  startNaming(op, { base, from = "", folded = false }) {
    const { root } = this.at.value;
    this.naming = { op, base: op === "rename" ? root : base, from, root, folded, sending: false };
    this.unfolded = "";
    this.name.set_value(from ? from.slice(root.length + 1) : "");
    this.name.focus();
    this.cx.notify();
  }

  /** It answers for the opening it was sent from: one that was left, or followed by another, changes nothing. */
  async finishNaming() {
    const { naming } = this;
    const name = this.name.value().trim();
    if (!naming || naming.sending || naming.root !== this.at.value.root || !name || pathProblem(name)) return;
    const { op, base, from, root, folded } = naming;
    const path = `${base}/${name}`;
    naming.sending = true;
    this.cx.notify();
    const { ok, data } = await send(op === "rename" ? { type: "rename_path", from, to: path } : op === "folder" ? { type: "create_dir", path } : { type: "create_file", path });
    naming.sending = false;
    if (ok && this.naming === naming && this.at.value.root === root && store.getState().ui.ide_open) {
      this.naming = null;
      if (folded) this.expand(base, true);
      if (op === "file") this.open(data?.path ?? path);
    }
    if (ok) this.reread();
    this.cx.notify();
  }

  /** What was done to the files shows at once: the core's own tree follows by itself. */
  reread() {
    if (!this.streams.value) void this.tree.refresh(this.at.value.root, this.filter.value().trim());
  }

  /** One copy or Trash at a time, as the core has it. */
  async act(path, request) {
    if (this.acting) return { ok: false };
    this.acting = path;
    this.cx.notify();
    const result = await send(request);
    this.acting = "";
    if (result.ok && this.unfolded === path) this.unfolded = "";
    if (result.ok) this.reread();
    this.cx.notify();
    return result;
  }

  async duplicate(path) {
    const { ok, data } = await this.act(path, { type: "fs_copy", from: path, to: path, unique: true });
    if (ok && data?.skipped?.length > 0) toast(`Left out of the copy: ${data.skipped.map((one) => one.path).join(", ")}`, "warning");
  }

  /** `undoable`: the core asks first only where it could not bring it back. */
  async trash(path) {
    const { root } = this.at.value;
    const { data } = await this.act(path, { type: "delete_path", path, undoable: true });
    const [restore] = data?.restore ?? [];
    if (restore) this.trashed = { ...restore, root };
    this.cx.notify();
  }

  async untrash() {
    const { trashed } = this;
    this.trashed = null;
    this.cx.notify();
    const { ok } = await send({ type: "restore_path", id: trashed.id });
    // its place may be taken: it can be asked for again once that is free
    if (!ok) this.trashed ??= trashed;
    else this.reread();
    this.cx.notify();
  }

  /** The field for a name, and what brings back what went to the Trash: of this checkout only. */
  fileNotices() {
    const { root } = this.at.value;
    const [naming, trashed] = [this.naming, this.trashed].map((one) => (one?.root === root ? one : null));
    const rows = [];
    if (naming) {
      const { icon, label, verb } = NAMING[naming.op];
      const name = this.name.value().trim();
      const why = name ? pathProblem(name) : "";
      rows.push(
        Stack.new()
          .spacing("xs")
          .child(muted(naming.op === "rename" ? `${label} ${baseName(naming.from)}` : `${label} in ${naming.base === root ? baseName(root) : naming.base.slice(root.length + 1)}`))
          .child(
            Row.new()
              .spacing("xs")
              .child(Input.new(this.name).label(label).size("sm").prefix(Icon.new(icon).size("sm").ink("muted")).invalid(why !== "").disabled(naming.sending).flex_1().min_w_0())
              .child(Button.new("file-name-go").label(verb).size("sm").variant("primary").loading(naming.sending).disabled(name === "" || why !== "").on_click(() => void this.finishNaming()))
              .child(
                IconButton.new("file-name-cancel", "close", "Cancel").size("sm").on_click((_, cx) => {
                  this.naming = null;
                  cx.notify();
                }),
              ),
          )
          .when(why !== "", (stack) => stack.child(Text.new(why).size("sm").ink("danger").wrap())),
      );
    }
    if (trashed) {
      rows.push(
        Row.new()
          .spacing("xs")
          .child(muted(`${baseName(trashed.path)} is in the Trash`).flex_1().min_w_0().truncate())
          .child(Button.new("file-restore").label("Undo").icon("undo-2").size("sm").on_click(() => void this.untrash()))
          .child(
            IconButton.new("file-restore-dismiss", "close", "Leave it in the Trash").size("sm").on_click((_, cx) => {
              this.trashed = null;
              cx.notify();
            }),
          ),
      );
    }
    return rows;
  }

  /** What can be done with a file or a folder, under its row. */
  fileActions({ path, name, dir, expanded }) {
    const act = (id, icon, label, on) => IconButton.new(`${id}:${path}`, icon, `${label} ${name}`).size("sm").variant("ghost").disabled(this.acting !== "").on_click(on);
    const inside = { base: path, folded: !expanded };
    return Row.new()
      .spacing("xs")
      .inset("lg", "xxs")
      .when(dir, (row) =>
        row.child(act("file-new", "file", "New file in", () => this.startNaming("file", inside))).child(act("folder-new", "folder", "New folder in", () => this.startNaming("folder", inside))),
      )
      .child(act("file-rename", "pencil", "Rename or move", () => this.startNaming("rename", { base: folderOf(path), from: path })))
      .child(act("file-duplicate", "gallery-vertical-end", "Duplicate", () => void this.duplicate(path)))
      .child(act("file-reveal", "external-link", "Reveal in Finder:", () => void send({ type: "reveal_in_finder", path })))
      .child(
        act("file-copy-path", "copy", "Copy the path of", (_, cx) => {
          cx.write_to_clipboard(path);
          toast("Path copied", "success");
        }),
      )
      .child(act("file-trash", "delete", "Move to the Trash:", () => void this.trash(path)));
  }

  fileRow(file, status, filtering) {
    const { path, rel, name, dir, expanded, ignored, error, more, note: said, preview_tab } = file;
    if (more) return Row.new().inset("md", "xs").child(muted(said ?? `${more} more: filter to find them`));
    const depth = filtering ? 0 : rel.split("/").length - 1;
    const [tone, letter] = status === undefined || status === "folder" ? [] : statusBadge(status);
    return Row.new()
      .spacing("xs")
      .inset("sm", "xxs")
      .label(dir ? `${name}, folder` : name)
      .selected(preview_tab !== undefined)
      .on_click(() => void (dir ? this.expand(path, !expanded) : this.open(path)))
      .child(Stack.new().w(depth * 12).flex_none())
      .child(Icon.new(expanded ? "chevron-down" : "chevron-right").size("sm").ink("muted").opacity(dir ? 1 : 0))
      .child(Icon.new(fileIcon(file)).size("sm").ink(ignored ? "muted" : dir ? "accent" : "secondary"))
      .child(Text.new(filtering ? rel : name).size("sm").ink(ignored ? "muted" : "primary").flex_1().min_w_0().truncate())
      .when(error, (row) => row.child(Text.new(error).size("xs").ink("danger")))
      .when(status === "folder", (row) => row.child(Icon.new("asterisk").size("sm").ink("warning")))
      .when(letter, (row) => row.child(Badge.new(letter).tone(tone)))
      .when(!error, (row) =>
        row.child(
          IconButton.new(`file-more:${path}`, "ellipsis", `Actions for ${name}`)
            .size("sm")
            .variant("ghost")
            .selected(this.unfolded === path)
            .loading(this.acting === path)
            .on_click((_, cx) => {
              cx.stop_propagation(); // the row under it opens the file
              this.unfolded = this.unfolded === path ? "" : path;
              cx.notify();
            }),
        ),
      );
  }

  async showIgnored(on) {
    if ((await send({ type: "set_files_hide_ignored", hide: !on })).ok) this.reread();
  }

  explorer() {
    const { root } = this.at.value;
    const hidden = this.files.value?.hide_ignored === true;
    /** @type {any} */
    const files = this.streams.value ? (this.files.value ?? {}) : this.tree.view();
    const rows = (files.visible ?? []).filter((file) => file.rel !== "" || file.more);
    const { page = 0, pages = 0, filter = "" } = files;
    const status = statusByPath(this.changes().files);
    const turn = (to) => () => void send({ type: "explorer_page", page: to });
    return [
      Stack.new()
        .flex_none()
        .spacing("sm")
        .inset("md", "sm")
        .child(
          Row.new()
            .spacing("xs")
            .child(SearchInput.new(this.filter).label("Filter files").clearable().size("sm").flex_1().min_w_0())
            .child(IconButton.new("files-new-file", "file", "New file").size("sm").on_click(() => this.startNaming("file", { base: root })))
            .child(IconButton.new("files-new-folder", "folder", "New folder").size("sm").on_click(() => this.startNaming("folder", { base: root })))
            .child(IconButton.new("files-collapse", "folder-closed", "Collapse all folders").size("sm").on_click(() => this.collapse()))
            .child(IconButton.new("files-refresh", "refresh-cw", "Refresh").size("sm").loading(this.listed.loading).on_click(() => this.refresh())),
        )
        .child(Switch.new("files-ignored").label("Show ignored").checked(!hidden).on_change((on) => void this.showIgnored(on)))
        .children(this.fileNotices()),
      rows.length > 0
        ? ScrollArea.new("files").flex_1().min_h_0().children(rows.flatMap((file) => [this.fileRow(file, status.get(file.rel), filter !== ""), ...(this.unfolded === file.path && !file.more ? [this.fileActions(file)] : [])]))
        : files.loading || files.filter_pending
          ? EmptyState.new("Reading the files…").icon("folder")
          : files.error
            ? EmptyState.new("The files could not be read").icon("folder").description(files.error)
            : filter
              ? EmptyState.new(`No file matches “${filter}”`).icon("search")
              : EmptyState.new("No files here").icon("folder").description(hidden ? "Ignored files are hidden." : ""),
      ...(pages > 1
        ? [
            Row.new()
              .flex_none()
              .justify("between")
              .inset("md", "xs")
              .child(IconButton.new("files-previous", "chevron-left", "Previous page").size("sm").disabled(page === 0).on_click(turn(page - 1)))
              .child(muted(`Page ${page + 1} of ${pages}`))
              .child(IconButton.new("files-next", "chevron-right", "Next page").size("sm").disabled(page >= pages - 1).on_click(turn(page + 1))),
          ]
        : []),
    ];
  }

  // ---- changes ----

  changeRow(row, selected) {
    const { file, group } = row;
    const [tone, letter] = statusBadge(file.status);
    const key = `${group}:${file.status}:${file.path}`;
    const { path, status } = file;
    const act = (id, icon, label, what, request) =>
      IconButton.new(`${id}:${key}`, icon, `${label} ${path}`)
        .size("sm")
        .variant("ghost")
        .disabled(this.busy !== "")
        .loading(this.busy === `${what} ${key}`)
        .on_click((_, cx) => {
          cx.stop_propagation(); // the row under it shows the diff
          void this.git(`${what} ${key}`, { ...request, path, status });
        });
    const [name, ...folders] = path.replace(/\/$/, "").split("/").reverse();
    return Row.new()
      .id(`change:${key}`)
      .min_h(CHANGE_ROW)
      .spacing("xs")
      .inset("sm", "xxs")
      .label(path)
      .selected(selected)
      .on_click(() => void this.select(row))
      .child(Stack.new().w(LETTER).flex_none().align("center").child(Badge.new(letter).tone(tone)))
      .child(
        Row.new()
          .flex_1()
          .min_w_0()
          .spacing("xs")
          .child(Text.new(name).size("sm").min_w_0())
          // the folder gives way before the name does
          .child(muted(folders.reverse().join("/")).flex_1().flex_basis(0).min_w_0()),
      )
      .when(file.added > 0 && !file.binary, (row) => row.child(Text.new(`+${file.added}`).size("xs").ink("success").mono()))
      .when(file.removed > 0 && !file.binary, (row) => row.child(Text.new(`-${file.removed}`).size("xs").ink("danger").mono()))
      .when(group === "staged", (row) => row.child(act("unstage", "minus", "Unstage", "unstage", { type: "changes_unstage" })))
      .when(group === "unstaged" || group === "untracked", (row) =>
        row.child(act("revert", "undo-2", "Revert", "revert", { type: "changes_discard" })).child(act("stage", "plus", "Stage", "stage", { type: "changes_stage" })),
      );
  }

  /** The title of a group, with what is done to all of it. */
  groupTitle({ id, title, files }) {
    const section = Section.new(title).count(files.length);
    const act = (icon, tip) => IconButton.new(`all:${id}`, icon, tip).size("sm").variant("ghost").on_click(() => void this.all({ id, files }));
    if (this.run && this.busy === `all ${id}`) return section.action(act("close", `Stop: ${this.run.done} of ${this.run.of} done`));
    return section.action(act(id === "staged" ? "minus" : "plus", id === "staged" ? "Unstage all" : `Stage all ${title.toLowerCase()}`).disabled(this.busy !== ""));
  }

  /** The files of the branch's own commits, folded until they are asked for. */
  commitsTitle(files) {
    const base = this.files.value?.worktree_default_branch || "the default branch";
    const tip = `${this.history ? "Hide" : "Show"} what this branch changed since ${base}`;
    return Section.new("Committed")
      .count(files.length)
      .action(
        IconButton.new("commits-fold", this.history ? "chevron-down" : "chevron-right", tip).size("sm").variant("ghost").on_click((_, cx) => {
          this.history = !this.history;
          cx.notify();
        }),
      );
  }

  /** The changes under the titles of their groups, with the one that is in the big area marked. @returns {any} */
  changeList(files, committed) {
    const listed = this.listedChanges();
    const rows = changeRows(listed);
    const shown = listed.find((file) => file.selected);
    const { choosing } = this;
    const coming = choosing && (!("before" in choosing) || choosing.before === this.files.value?.changes) ? choosing : null;
    const chosen = findChange(rows, coming ?? (shown && { path: shown.path, scope: shown.scope, staged: shown.showing_staged === true }));
    const drawn = [];
    let reveal = -1;
    const title = (section) => drawn.push(Stack.new().inset("sm", "none").child(section));
    for (const group of changeGroups(listed)) {
      if (group.files.length === 0 || group.id === "committed") continue;
      title(this.groupTitle(group));
      for (const row of rows.filter((one) => one.group === group.id)) {
        if (row === chosen) reveal = drawn.length;
        drawn.push(this.changeRow(row, row === chosen));
      }
    }
    if (committed.length > 0) title(this.commitsTitle(committed));
    for (const row of rows.filter((one) => one.group === "committed")) {
      if (row === chosen) reveal = drawn.length;
      drawn.push(this.changeRow(row, row === chosen));
    }
    if (this.history && committed.length > COMMITTED_MAX) drawn.push(Row.new().inset("sm", "xs").child(muted(`${committed.length - COMMITTED_MAX} more`)));
    const list = div().flex_1().min_h_0().w_full().track_focus(this.keys).tab_index(0);
    list.on_key_down((event, cx) => this.changeKey(event, cx));
    return list.child(ScrollArea.new("changes").reveal(reveal).children(drawn));
  }

  changed() {
    const { files, committed, loading, error } = this.changes();
    const staged = files.filter((file) => file.staged).length;
    const committing = this.busy === "commit";
    if (error) return [EmptyState.new("No changes to show").icon("worktree").description(error)];
    const rows = changeRows(this.listedChanges());
    const at = this.current(rows);
    const go = (id, icon, tip, by) => IconButton.new(id, icon, tip).size("sm").variant("ghost").on_click(() => this.step(by));
    const commit = div().flex_none().w_full();
    commit.on_key_down((event, cx) => event.keystroke === "cmd-enter" && this.changeKey(event, cx));
    return [
      ...(rows.length > 0
        ? [
            Row.new()
              .flex_none()
              .inset("md", "xs")
              .child(muted(at ? `${at.index + 1} of ${rows.length}` : "").flex_1())
              .child(go("change-previous", "chevron-up", "Previous file (K)", -1))
              .child(go("change-next", "chevron-down", "Next file (J)", 1)),
          ]
        : []),
      files.length + committed.length > 0
        ? this.changeList(files, committed)
        : EmptyState.new(loading ? "Reading the changes…" : "No changes").icon("worktree").description(loading ? "" : "Everything here is committed."),
      Divider.new(),
      commit.child(
        Stack.new()
          .spacing("sm")
          .inset("md")
          .child(TextArea.new(this.message).label("Commit message").height(64).disabled(committing))
          .child(
            Row.new()
              .justify("between")
              .child(muted(staged > 0 ? `${staged} staged` : "Nothing staged"))
              .child(Button.new("commit").label("Commit").icon("check").tooltip("Commit what is staged (⌘↩)").variant("primary").loading(committing).disabled(!this.ready()).on_click(() => void this.commit())),
          ),
      ),
    ];
  }

  // ---- search ----

  plan() {
    return searchPlan(this.query.value(), { regex: this.regex, glob: this.glob.value() });
  }

  search() {
    const { ask } = this.plan();
    if (ask === this.asked) return;
    this.asked = ask;
    send({ type: "search_project", text: ask });
  }

  hit(file, { line, text }, ask) {
    return Row.new()
      .spacing("sm")
      .inset("lg", "xxs")
      .label(`${file.rel}, line ${line}`)
      .on_click(() => this.open(file.path, line))
      .child(Text.new(String(line)).size("xs").ink("muted").mono().w(32).flex_none())
      .child(HighlightedText.new(excerpt(text, ask), ask).flex_1().min_w_0());
  }

  found() {
    const { ask, error, keeps } = this.plan();
    const text = this.query.value();
    const files = ask ? hitsByFile(this.files.value?.search_results ?? [], this.at.value.root, keeps) : [];
    const count = files.reduce((sum, file) => sum + file.hits.length, 0);
    const all = (this.files.value?.search_results ?? []).length;
    return [
      Stack.new()
        .flex_none()
        .spacing("sm")
        .inset("md", "sm")
        .child(SearchInput.new(this.query).label("Search in project").clearable().invalid(error !== ""))
        .child(Input.new(this.glob).label("Files to search").size("sm").prefix(Icon.new("file").size("sm").ink("muted")).clearable())
        .child(
          Row.new()
            .spacing("md")
            .child(
              Checkbox.new("search-regex")
                .label("Regex")
                .checked(this.regex)
                .on_change((on, cx) => {
                  this.regex = on;
                  this.search();
                  cx.notify();
                }),
            )
            // the core's search is of the text as it is written: there is no other
            .child(Checkbox.new("search-case").label("Match case").checked().disabled(true)),
        )
        .when(error, (stack) => stack.child(Text.new(error).size("sm").ink("danger").wrap()))
        .when(count > 0, (stack) => stack.child(muted(`${count} ${count === 1 ? "hit" : "hits"} in ${files.length} ${files.length === 1 ? "file" : "files"}`)))
        .when(all >= 200, (stack) => stack.child(note("The search stops at 200 lines: use more words to see others."))),
      files.length > 0
        ? ScrollArea.new("hits")
            .flex_1()
            .min_h_0()
            .children(
              files.map((file) =>
                Stack.new()
                  .child(
                    Row.new()
                      .spacing("xs")
                      .inset("md", "xs")
                      .child(Icon.new(fileIcon({ name: file.rel, dir: false, expanded: false })).size("sm"))
                      .child(Text.new(file.rel).size("sm").weight("medium").flex_1().min_w_0().truncate())
                      .child(Badge.new(String(file.hits.length))),
                  )
                  .children(file.hits.map((hit) => this.hit(file, hit, ask))),
              ),
            )
        : text.trim() === ""
          ? EmptyState.new("Search this project").icon("search").description("Finds text as it is written, in the files git knows.")
          : EmptyState.new("No hits").icon("search").description("They show as they are found."),
    ];
  }

  // ---- the drawer ----

  /** What a change of the checkout or of the tab asks for, and being opened or called again. After the draw: a draw sends nothing. */
  follow() {
    const { root } = this.at.value;
    const tab = TABS[this.tab.value];
    const called = this.called.value;
    const streams = this.streams.value;
    if (this.seen?.root === root && this.seen.tab === tab && this.seen.called === called && this.seen.streams === streams) return;
    const moved = this.seen !== undefined && this.seen.root !== root;
    // the words in the filter are for whichever tree is on screen now
    const other = streams && this.seen?.streams === false && this.filter.value().trim() !== (this.files.value?.filter ?? "");
    this.seen = { root, tab, called, streams };
    Promise.resolve().then(() => {
      if (tab === "search") this.query.focus();
      if (moved) {
        this.asked = ""; // the core let its search go with the checkout
        this.search();
      }
      if (other) this.sendFilter();
      this.ask();
    });
  }

  render() {
    const { root, name, branch } = this.at.value;
    const tab = this.tab.value;
    const count = this.changes().files.length;
    this.follow();
    const none = EmptyState.new("No project is open")
      .icon("folder")
      .description("Its files, changes and search are here.")
      .action(Button.new("ide-add").label("Open a project").variant("primary").on_click(() => setUi({ new_menu_open: true })));
    return Panel.new()
      .child(
        Row.new()
          .flex_none()
          .spacing("sm")
          .inset("md", "sm")
          .child(Text.new(name || "IDE").weight("semibold").min_w_0().truncate())
          .child(
            Row.new()
              .flex_1()
              .min_w_0()
              .overflow_hidden()
              .when(branch !== "", (row) => row.child(Button.new("ide-checkout").label(branch).icon("worktree").tooltip("Other checkouts, and what to do in this one").size("sm").variant("ghost").on_click(() => void this.checkouts.open(root, name)))),
          )
          .child(IconButton.new("ide-close", "close", "Close the IDE").size("sm").on_click(() => setUi({ ide_open: false }))),
      )
      .child(Stack.new().flex_none().inset("md", "none").child(Tabs.new("ide-tabs", ["Explorer", count > 0 ? `Changes ${count}` : "Changes", "Search"]).index(tab).on_select((index) => setUi({ ide_tab: TABS[index] }))))
      .child(Divider.new())
      .children(root ? [this.explorer, this.changed, this.found][tab].call(this) : [none])
      .children(this.checkouts.render());
  }
}
