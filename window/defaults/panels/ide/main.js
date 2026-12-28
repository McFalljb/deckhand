// The IDE drawer: the files of the checkout on screen, its changes, and a search through it. The core
// reads the files and has the changes; this draws what it says and sends what the user asks for. The search
// is the window's own (search.js), and so are branches, fetch, pull and push (git.js) and the commits (history.js).
// `ui.ide_open` shows it (layouts/main.json), `ui.ide_tab` is its tab.

import { View, div } from "gpui-kit";
import { sidebarGround } from "../sidebar/ground.js";
import {
  Badge, Button, Divider, EmptyState, Icon, IconButton, Panel, Row, ScrollArea, Section, Stack, Tabs, Text, TextArea, TextAreaState, Tooltip,
} from "deckhand-ui";
import { setUi, store, toast, watch } from "deckhand";
import { shallow } from "../../lib/store.js";
import { isOffline, went, whyNot } from "../settings/model.js";
import { ask, can, send } from "./send.js";
import { Checkouts } from "./checkouts.js";
import { Explorer } from "./explorer.js";
import { Git } from "./git.js";
import { headOf } from "./git_model.js";
import { History } from "./history.js";
import { TABS, baseName, changeGroups, changeRows, changesFront, changesTabs, checkout, frontOf, committed, fileTab, fileToOpen, findChange, repoRoot, sessionFor, sessionHere, sessionOn, stagedWithAll, statusBadge, uncommitted } from "./model.js";
import { Outline } from "./outline.js";
import { Search } from "./search.js";

/** How often git's word is asked for while no Changes tab has the core say it by itself. */
const ASK_EVERY = 4000;
/** So long after one reading ended, the next starts, however much changes: not for what the user does here. */
const REST = 500;
/** As wide as the widest of git's letters: the names under each other start at one place. */
const LETTER = 22;
/** As high as a row with buttons in it. */
const CHANGE_ROW = 28;
/** So many of the files a branch changed are listed. */
const COMMITTED_MAX = 300;
/** No change was chosen: the arrow keys start at the top. */
const NONE_CHOSEN = Object.freeze({ path: "", scope: "uncommitted", staged: false, index: 0 });

const UNREAD = Object.freeze({ files: [], loading: true, error: "" });

const muted = (text) => Text.new(text).size("sm").ink("muted");
const note = (text) => muted(text).wrap();

export default class Ide extends View {
  init(_, cx) {
    this.titleHere = watch((s) => !!s.ui.title_over_ide);
    this.cx = cx; // good across an `await`, which a handler's is not
    this.at = watch(checkout, shallow);
    this.compact = Number(store.getState().ui.ide_width ?? 300) < 300; // until the first layout
    this.tab = watch((s) => Math.max(0, TABS.indexOf(String(s.ui.ide_tab))));
    this.files = watch((s) => s.views.file_tree);
    this.repos = watch(changesTabs, (a, b) => a.length === b.length && a.every((row, i) => shallow(row, b[i])));
    this.selected = watch(changesFront);
    this.offline = watch(isOffline);
    this.can = watch((s) => s.views.actions?.can);
    this.branch = new Git(cx, { send, root: () => this.at.value.root, moved: () => this.moved() });
    this.checkouts = new Checkouts(send, this.branch);
    this.explorer = new Explorer(cx, { send, root: () => this.at.value.root, repo: () => this.repo(), changed: () => this.said().files, ask: () => void this.ask() });
    // the file in front, while the Explorer follows it, and what the window's own actions ask of it
    this.front = watch((s) => (s.ui.ide_open === true && s.ui.ide_follow === true ? fileTab(s)?.tab : undefined));
    this.wish = watch((s) => JSON.stringify(s.ui.explorer_ask ?? "")); // (its text: `ui` is another object after every change)
    this.gitWish = watch((s) => JSON.stringify(s.ui.ide_git_ask ?? ""));
    // Moves when the drawer opens and when its search is asked for again. The openings are counted here:
    // while it is closed nothing of it is drawn, so no draw sees that it was.
    let [open, times, shown, session, where, over] = [false, 0, "", sessionOn(store.getState()), "", undefined];
    this.called = watch((s) => {
      const { ide_open, ide_root, ide_tab, ide_note, ide_commit } = s.ui;
      const { root } = checkout(s);
      const now = `${ide_open === true} ${root}`;
      // Menus, questions and unfinished names belong to one checkout.
      if (now !== shown) {
        this.checkouts.leave();
        this.commits?.stop(); // (the first time there is none yet)
        this.explorer.dropNaming();
        this.explorer.dismissQuestions();
      }
      const moved = sessionOn(s) !== session;
      [shown, session] = [now, sessionOn(s)];
      // (the session that a change is about to be shown in is no other)
      if (ide_root && (ide_open !== true || (moved && !this.opening))) this.letGo(ide_root, moved);
      if (ide_note && (ide_open !== true || ide_tab !== "changes" || moved || root !== where)) this.unsay("ide_note", ide_note);
      // a commit's diff is over the tabs until the user goes to one
      const front = frontOf(s);
      if (ide_commit && (ide_open !== true || ide_tab !== "history" || moved || root !== where || front !== over)) this.unsay("ide_commit", ide_commit);
      over = front;
      if (root !== where) [this.choosing, this.chosen, where] = [null, NONE_CHOSEN, root];
      if (s.ui.ide_open === true && !open) times++;
      open = s.ui.ide_open === true;
      return `${times} ${s.ui.ide_search_focus ?? 0} ${s.ui.ide_replace_focus ?? 0}`;
    });

    /** What `changes.list` last said of `this.at`: shown while the core does not stream it. `top`: where its paths start. */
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
    /** The Changes tab that is being opened, `{ root, tab }`: all who need it wait for the one. */
    this.opening = null;
    this.message = TextAreaState.new("Commit message");
    this.message.on("change", (_, cx) => cx.notify());

    this.outline = new Outline(cx, send);
    // the file it is of, while it can be seen
    this.outlined = watch((s) => (s.ui.ide_open === true && !["changes", "history", "search"].includes(String(s.ui.ide_tab)) ? fileTab(s)?.tab : undefined));
    this.folded = watch((s) => s.ui.ide_outline_folded === true);

    this.commits = new History(cx, () => this.at.value.root);
    this.search = new Search(cx, send, () => this.at.value.root);
    // `search_next` and `search_prev`: "3 -1", each press counted. They work while the drawer is closed.
    let pressed = store.getState().ui.ide_search_step;
    watch(({ ui }) => {
      if (ui.ide_search_step === pressed) return;
      pressed = ui.ide_search_step;
      const by = Number(String(pressed).split(" ")[1]);
      Promise.resolve().then(() => this.search.step(by));
    });
    // A Changes tab with nothing chosen in it says to choose a file, and those are here: they are shown when
    // one comes in front, whoever opened it, once it was read. What the user goes to then stays.
    let [front, came, reads, beside] = [changesFront(store.getState()), false, false, store.getState().ui.ide_tab];
    watch((s) => {
      const { ui, views: { file_tree: files } } = s;
      const selected = changesFront(s);
      if (ui.ide_tab !== beside && ["history", "search"].includes(String((beside = ui.ide_tab)))) came = false;
      if (selected !== front) [front, came, reads] = [selected, Boolean(selected), false];
      reads ||= files?.loading === true;
      if (!came || ui.ide_open !== true || !files || files.loading || (!files.changes.length && !reads)) return;
      came = false;
      if (files.changes.length && ui.ide_tab !== "changes" && !files.selected) Promise.resolve().then(() => setUi({ ide_tab: "changes" }));
    });
    // `undo_replace` works from anywhere too, and what it did is looked at here
    let replaced = store.getState().ui.ide_replaced;
    watch(({ ui }) => {
      if (ui.ide_replaced === replaced) return;
      replaced = ui.ide_replaced;
      Promise.resolve().then(() => this.search.replaced(replaced));
    });
    this.replacing = store.getState().ui.ide_replace_focus; // `replace_project`, each press counted

    // files came or went, or git's own folder changed, as the core or the window saw it: that is not waited for
    const touches = ({ ui }) => [ui.files_touched, ui.git_touched];
    let touched = touches(store.getState());
    /** What changed and is not read again yet: git's own folder too, or files alone. @type {{ git: boolean } | null} */
    this.due = null;
    this.rereading = false;
    this.reread_at = 0; // when the last one ended
    watch((state) => {
      const [files, git] = touches(state);
      if (files === touched[0] && git === touched[1]) return;
      const moved = git !== touched[1];
      touched = [files, git];
      Promise.resolve().then(() => this.reread(moved));
    });

    this.ask();
    // (and git's folder may be elsewhere, where nobody watches it: a worktree's is)
    cx.timer.every(ASK_EVERY, () => this.reread(true));
  }

  /** Has what is shown read again, once for all that changed since. `git`: the branch too. */
  reread(git) {
    this.due = { git: git || this.due?.git === true };
    const { tree } = this.explorer;
    if (this.rereading) return;
    const again = () => this.due && this.reread(this.due.git);
    if (tree.reading) return void tree.reading.then(again);
    const rest = Math.max(this.reread_at, tree.ended) + REST - Date.now();
    this.resting?.cancel();
    if (rest > 0) return void (this.resting = this.cx.timer.after(rest, again));
    const { due } = this;
    this.due = null;
    this.rereading = true;
    void this.ask(true, due.git).finally(() => {
      this.rereading = false;
      this.reread_at = Date.now();
      again();
    });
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

  /** Takes back what the big area shows in the place of the tabs. As `letGo`: not from within a selector. */
  unsay(key, what) {
    Promise.resolve().then(() => store.getState().ui[key] === what && setUi({ [key]: null }));
  }

  /** The checkout is on another branch or commit. */
  moved() {
    void this.ask();
    if (store.getState().ui.ide_tab === "history") this.commits.start();
    else this.commits.asked = ""; // it is read when it is shown
  }

  // ---- git ----

  /** Has what is shown read, while the drawer is open. `files`: its files too, and `branch`: how that stands. */
  async ask(files = true, branch = files) {
    const { ide_open, ide_tab } = store.getState().ui;
    if (this.offline.value || !this.can.value) return;
    if (branch && ide_open) void this.branch.refresh();
    const tree = files && ide_open && !["changes", "history", "search"].includes(String(ide_tab));
    await Promise.all([tree && this.explorer.refresh(), this.askChanges()]);
  }

  /** Has git's word on the checkout read, while no Changes tab streams it. */
  async askChanges() {
    const { root } = this.at.value;
    const { ide_open, ide_tab } = store.getState().ui;
    // (Search and History need no more than the count in the tab's name)
    if (!can("changes.list") || this.asking || !ide_open || !root || (["history", "search"].includes(String(ide_tab)) && this.listed.root === root) || this.streamed()) return;
    this.asking = true;
    // (a folder that is no repository is refused: that is not worth a message every time)
    const ended = await ask({ type: "changes.list", path: root });
    const data = ended.end === "ok" ? ended.reply : undefined;
    this.asking = false;
    if (this.at.value.root !== root) return void this.askChanges(); // that was of the checkout before
    const changed = data?.files ?? [];
    const listed = { root, top: data?.root ?? "", files: data?.loading && changed.length === 0 ? this.of(root) : changed, error: data ? data.problem ?? "" : whyNot(ended) || "No list received", loading: data?.loading === true };
    if (JSON.stringify(listed) !== JSON.stringify(this.listed)) {
      this.listed = listed;
      this.cx.notify();
    }
    this.again?.cancel();
    this.again = listed.loading ? this.cx.timer.after(400, () => void this.askChanges()) : undefined;
  }

  of(root) {
    return this.listed.root === root ? this.listed.files : [];
  }

  /** The git checkout `this.at` is in, which may be a folder above it. */
  repo() {
    return repoRoot(this.at.value.root, this.files.value, this.repos.value);
  }

  /** The changes the core streams: those of the Changes tab in front, when it is this checkout's. */
  streamed() {
    const files = this.files.value;
    const tab = this.repos.value.find((one) => one.tab === this.selected.value);
    return files && tab && tab.root === this.repo() ? { files: files.changes, loading: files.loading, error: files.problem } : null;
  }

  /** Git's word on this checkout, as far as there is one. */
  said() {
    return this.streamed() ?? (this.listed.root === this.at.value.root ? this.listed : UNREAD);
  }

  changes() {
    const said = this.said();
    return { files: uncommitted(said.files), committed: committed(said.files), loading: said.loading === true, error: said.error ?? "" };
  }

  /** What the list shows, top to bottom: the branch's commits are folded at first. */
  listedChanges() {
    const { files, committed } = this.changes();
    return this.history ? [...files, ...committed.slice(0, COMMITTED_MAX)] : files;
  }

  /** This checkout's Changes tab, which every change is made through. `front`: it has to be the tab on screen. */
  async changesTab(front, path = "") {
    const top = this.repo();
    const open = this.repos.value.find((repo) => repo.root === top && (!front || repo.tab === this.selected.value));
    if (open) return open.tab;
    if (!can("changes.open")) return;
    const { root } = this.at.value;
    if (this.opening?.root !== root) {
      const opening = { root, tab: Promise.resolve(undefined) };
      this.opening = opening; // before anything is sent: what the core does of it is told at once
      opening.tab = this.openChanges(root, path);
      void opening.tab.finally(() => {
        if (this.opening === opening) this.opening = null;
      });
    }
    return this.opening.tab;
  }

  /** In the session on screen; without one of this Mac's there, in one that is for the folder. */
  async openChanges(root, path) {
    const state = store.getState();
    if (state.ui.ide_note) setUi({ ide_note: null });
    const session = sessionHere(state) ? undefined : sessionFor(state, root);
    const alone = !session && !sessionHere(state);
    if (alone && !(await this.makeSession(root, path))) return undefined;
    if (this.at.value.root !== root) return undefined;
    const ended = await send({ type: "changes.open", ...(session && { session }), path: root });
    if (alone && this.choosing) this.keys.focus(); // the file took the keyboard
    return ended.end === "ok" && this.at.value.root === root ? ended.reply.tab : undefined;
  }

  /**
   * A folder that is only looked at has no session: the core makes it one when a file of it is opened. So a
   * changed one is, as if from the Explorer, and it stays open: a tab that is no preview takes the place of
   * none, and what the core answers may be one that was there. When no file can be, the big area says so.
   */
  async makeSession(root, path) {
    const { listed } = this;
    const file = fileToOpen(this.changes().files, path, root, listed.root === root ? listed.top : "");
    if (file && went(await send({ type: "file.open", path: file }))) return true;
    const { ide_open, ide_tab } = store.getState().ui;
    if (ide_open && ide_tab === "changes" && this.at.value.root === root) {
      setUi({ ide_note: { title: `${baseName(root)} has no session yet`, text: "Changes are shown in a session. Open one of the folder's files in the Explorer, or start a session there." } });
    }
    return false;
  }

  /** Shows a change in the big area, and leaves the keyboard in the list. Of several asked for at once the last is shown.
   * @param {ReturnType<typeof changeRows>[number]} row */
  async select({ file, staged, index }) {
    if (!can("changes.select")) return;
    const { path, scope, status } = file;
    const mine = { path, scope, staged };
    this.choosing = mine;
    this.chosen = { ...mine, index };
    this.keys.focus();
    this.cx.notify();
    const tab = await this.changesTab(true, path);
    if (this.choosing !== mine) return;
    const taken = tab && went(await send({ type: "changes.select", tab, change: { file: { path, state: status }, scope, staged } }));
    if (this.choosing !== mine) return;
    this.choosing = taken ? { ...mine, before: this.files.value } : null;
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
    const shown = !this.chosen.path && this.streamed() && this.files.value.selected;
    return findChange(rows, shown ? { ...shown, path: shown.file.path } : this.chosen);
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
    const done = await this.git(`${verb} ${at.group}:${status}:${path}`, { type: `changes.${verb}`, file: { path, state: status } });
    // (unless another was chosen meanwhile, or another checkout)
    if (done && near && this.at.value.root === root && ["", path].includes(this.chosen.path)) void this.select(near);
  }

  /** Stages all of a group, or unstages it, a file at a time as the core does it. Asked again, it stops. */
  async all({ id, files }) {
    if (this.run) this.run.stop = true;
    if (this.busy) return;
    const type = id === "staged" ? "changes.unstage" : "changes.stage";
    if (!can(type)) return;
    const root = this.at.value.root;
    const taken = files.filter((file) => id === "staged" || stagedWithAll(file));
    const left = files.filter((file) => !taken.includes(file)).map((file) => baseName(file.path));
    const run = { done: 0, of: taken.length, stop: false };
    [this.busy, this.run] = [`all ${id}`, run];
    this.cx.notify();
    const tab = await this.changesTab(false);
    const refused = [];
    for (const { path, status } of tab ? taken : []) {
      if (run.stop || root !== this.at.value.root || !can(type)) break;
      const ended = await ask({ type, tab, file: { path, state: status } });
      if (!went(ended)) refused.push(`${baseName(path)}: ${whyNot(ended) || "declined"}`);
      if (ended.end === "unknown") break;
      run.done++;
      this.cx.notify();
    }
    [this.busy, this.run] = ["", null];
    if (refused.length > 0) toast(refused.length === 1 ? refused[0] : `${refused[0]}, and ${refused.length - 1} more`, "danger");
    if (left.length > 0) toast(`Left out, stage by itself: ${left.slice(0, 3).join(", ")}${left.length > 3 ? ` and ${left.length - 3} more` : ""}`, "warning");
    this.cx.notify();
    this.ask();
  }

  /** Has git do one thing at a time; the answer comes when it is done. Whether it was.
   * @param {{ type: "changes.stage" | "changes.unstage" | "changes.discard", trash?: boolean, file: import("../../lib/protocol.gen.js").ChangedFile } | { type: "changes.commit", message: string }} request */
  async git(what, request) {
    if (this.busy || !can(request.type)) return false;
    const root = this.at.value.root;
    this.busy = what;
    this.cx.notify();
    const tab = await this.changesTab(false, "file" in request ? request.file.path : "");
    const done = tab && root === this.at.value.root ? went(await send({ ...request, tab })) : false;
    this.busy = "";
    this.cx.notify();
    this.ask();
    return done;
  }

  /** Whether there is something to commit, and a message for it. */
  ready() {
    return can("changes.commit") && this.busy === "" && this.message.value().trim() !== "" && this.changes().files.some((file) => file.staged);
  }

  /** A hook may refuse it: the message goes only when it is in. */
  async commit() {
    if (!this.ready()) return;
    const text = this.message.value();
    if (await this.git("commit", { type: "changes.commit", message: text.trim() }) && this.message.value() === text) this.message.set_value("");
  }

  // ---- changes ----

  changeRow(row, selected) {
    const { file, group } = row;
    const [tone, letter] = statusBadge(file.status);
    const key = `${group}:${file.status}:${file.path}`;
    const { path, status } = file;
    // Git cannot restore a file at a new name. Only then may the core put it in the Trash.
    const trash = status === "untracked" || status === "added" || status === "renamed";
    const act = (id, icon, label, what, request) =>
      IconButton.new(`${id}:${key}`, icon, `${label} ${path}`)
        .size("sm")
        .variant("ghost")
        .disabled(this.busy !== "" || !can(request.type))
        .loading(this.busy === `${what} ${key}`)
        .on_click((_, cx) => {
          cx.stop_propagation(); // the row under it shows the diff
          void this.git(`${what} ${key}`, { ...request, file: { path, state: status } });
        });
    const [name, ...folders] = path.replace(/\/$/, "").split("/").reverse();
    const folder = folders.reverse().join("/");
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
        Tooltip.new(path).flex_1().min_w_0().child(
          (this.compact ? Stack.new().spacing("none") : Row.new().spacing("xs")).min_w_0()
            .child(Text.new(name).size("sm").weight(selected ? "semibold" : "medium").min_w_0().truncate())
            .child(Row.new().spacing("xs").when(!this.compact, (line) => line.flex_1().flex_basis(0))
              .when(!!folder, (line) => line.child(Text.new(folder).size("xs").ink("muted").flex_1().min_w_0().truncate()))
              .when(file.added > 0 && !file.binary, (line) => line.child(Text.new(`+${file.added}`).size("xs").ink("success").mono()))
              .when(file.removed > 0 && !file.binary, (line) => line.child(Text.new(`-${file.removed}`).size("xs").ink("danger").mono()))),
        ),
      )
      .when(group === "staged", (row) => row.child(act("unstage", "minus", "Unstage", "unstage", { type: "changes.unstage" })))
      .when(group === "unstaged" || group === "untracked", (row) =>
        row.child(act("revert", "undo-2", "Revert", "revert", { type: "changes.discard", ...(trash && { trash }) })).child(act("stage", "plus", "Stage", "stage", { type: "changes.stage" })),
      );
  }

  /** The title of a group, with what is done to all of it. */
  groupTitle({ id, title, files }) {
    const section = Section.new(title).count(files.length);
    const act = (icon, tip) => IconButton.new(`all:${id}`, icon, tip).size("sm").variant("ghost").on_click(() => void this.all({ id, files }));
    if (this.run && this.busy === `all ${id}`) return section.action(act("close", `Stop: ${this.run.done} of ${this.run.of} done`));
    return section.action(act(id === "staged" ? "minus" : "plus", id === "staged" ? "Unstage all" : `Stage all ${title.toLowerCase()}`).disabled(this.busy !== "" || !can(id === "staged" ? "changes.unstage" : "changes.stage")));
  }

  /** The files of the branch's own commits, folded until they are asked for. */
  commitsTitle(files) {
    const base = this.files.value?.default_branch || "the default branch";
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

  /** The changes under the titles of their groups, with the one that is in the big area marked. @returns {import("gpui-kit").Element} */
  changeList(files, committed) {
    const listed = this.listedChanges();
    const rows = changeRows(listed);
    const shown = this.streamed() && this.files.value.selected;
    const { choosing } = this;
    const coming = choosing && (!("before" in choosing) || choosing.before === this.files.value) ? choosing : null;
    const chosen = findChange(rows, coming ?? (shown && { ...shown, path: shown.file.path }));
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
    commit.on_drop(() => {}); // a file that is dropped on the message is not opened
    return [
      ...(rows.length > 0
        ? [
            Row.new()
              .flex_none()
              .inset("md", "xs")
              .child(muted(at ? `${at.index + 1} of ${rows.length}` : `${rows.length} ${rows.length === 1 ? "change" : "changes"}`).flex_1())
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
              .justify("between").flex_wrap().spacing("xs")
              .child(muted(staged > 0 ? `${staged} staged` : "Nothing staged"))
              .child(Button.new("commit").label("Commit").icon("check").tooltip("Commit what is staged (⌘↩)").variant("primary").loading(committing).disabled(!this.ready()).on_click(() => void this.commit())),
          ),
      ),
    ];
  }

  committedThere() {
    const box = div().flex_1().min_h_0().w_full().flex().flex_col();
    box.on_key_down((event, cx) => event.keystroke === "escape" && this.commits.leave(cx) && cx.stop_propagation());
    return [box.children(this.commits.render())];
  }

  // ---- the drawer ----

  /** What a change of the checkout or of the tab asks for, and being opened or called again. After the draw: a draw sends nothing. */
  follow() {
    const { root } = this.at.value;
    const tab = TABS[this.tab.value];
    const called = this.called.value;
    const [front, wish, gitWish] = [this.front.value, this.wish.value, this.gitWish.value];
    const { seen } = this;
    const outlined = this.outlined.value;
    if (outlined !== this.outline.own.tab) this.cx.timer.after(0, () => void this.outline.follow(outlined));
    if (seen?.root === root && seen.tab === tab && seen.called === called && seen.front === front && seen.wish === wish && seen.gitWish === gitWish) return;
    const moved = seen !== undefined && seen.root !== root;
    this.seen = { root, tab, called, front, wish, gitWish };
    // By a timer, which is this view's. What a promise does is done with whichever panel was drawn first, and
    // what an answer draws again is then that one.
    this.cx.timer.after(0, () => {
      if (tab === "search" && (seen?.tab !== tab || seen.called !== called)) {
        const { ide_search_text: words, ide_replace_focus } = store.getState().ui;
        if (words) setUi({ ide_search_text: null });
        this.search.call(words, ide_replace_focus !== this.replacing);
        this.replacing = ide_replace_focus;
      }
      if (moved) this.search.start();
      const git = JSON.parse(gitWish);
      if (git && gitWish !== seen?.gitWish) {
        setUi({ ide_git_ask: null }); // it is asked once
        void this.askedOfGit(git);
      } else if (tab === "history" && (seen?.tab !== tab || moved || seen.called !== called)) this.commits.call();
      const { what } = JSON.parse(wish);
      if (what && wish !== seen?.wish) {
        setUi({ explorer_ask: null }); // it is asked once
        this.explorer.asked(what);
      }
      else if (front && front !== seen?.front && tab === "tree") void this.explorer.revealActive(true);
      this.ask();
    });
  }

  /** What the window's own actions and the editor ask (`ui.ide_git_ask`). `was`: what the file was called in that commit. */
  async askedOfGit({ what, root = "", path = "", hash = "", was = "" }) {
    const here = this.at.value;
    if (what === "branches" && here.root) return void this.checkouts.open(here.root, here.name);
    if (what !== "history") {
      await this.branch.known(); // (the drawer may just have opened, on another checkout)
      if (this.at.value.root === here.root) this.branch.openMenu();
      return;
    }
    const turn = this.commits.newer();
    const now = root && (await this.branch.known())?.root;
    if (this.commits.turn !== turn) return;
    // a file of another checkout: the drawer goes there
    if (root && root !== now) setUi({ ide_root: root });
    this.commits.of(path);
    this.commits.words.focus(); // its arrow keys go through the list
    if (hash) await this.commits.show(hash, was || path);
  }

  navigation(tab, count) {
    const labels = ["Explorer", count > 0 ? `Changes ${count}` : "Changes", "History", "Search"];
    const select = (index) => setUi({ ide_tab: TABS[index] });
    if (!this.compact) return Stack.new().flex_none().inset("sm", "none").child(Tabs.new("ide-tabs", labels).index(tab).on_select(select));
    // A scrolling text strip hid Search and most of History at the drawer's minimum width.
    const icons = ["files", "file-diff", "git-commit-horizontal", "search"];
    return Row.new().flex_none().inset("xs").justify("between").flex_wrap()
      .children(labels.map((label, index) =>
        IconButton.new(`ide-view-${TABS[index]}`, icons[index], label)
          .variant(tab === index ? "primary" : "ghost")
          .selected(tab === index)
          .on_click(() => select(index)),
      ));
  }

  render(cx) {
    const { root, name } = this.at.value;
    // (git itself is asked more often than the core tells of another branch)
    const branch = this.branch.state && this.branch.of === root ? headOf(this.branch.state) : this.at.value.branch;
    const tab = this.tab.value;
    const count = this.changes().files.length;
    const branchChars = Array.from(branch);
    const actions = this.branch.bar();
    const limit = actions.length ? (this.compact ? 14 : 20) : this.compact ? 19 : 35;
    const branchLabel = branchChars.length > limit ? `…${branchChars.slice(1 - limit).join("")}` : branch;
    if (!this.offline.value && this.can.value) this.follow();
    else this.seen = undefined;
    const none = EmptyState.new("No project is open")
      .icon("folder")
      .description("Open a project to browse files, search code and review changes.")
      .action(Button.new("ide-add").label("Open a project").variant("primary").on_click(() => setUi({ new_menu_open: true })));
    const panel = sidebarGround(cx.theme().colors)
      .when(this.titleHere.value, (el) => el.child(Stack.new().h(44).flex_none()))
      .child(
        Row.new()
          .flex_none()
          .spacing("xs")
          .inset("sm")
          .child(Tooltip.new(root || "IDE").flex_1().min_w_0().overflow_hidden().child(
            Row.new().spacing("xs").child(Icon.new("folder-open").ink("accent").size("sm"))
              .child(Text.new(name || "IDE").flex_1().min_w_0().weight("semibold").truncate()),
          ))
          .child(IconButton.new("ide-close", "close", "Close the IDE").size("sm").on_click(() => setUi({ ide_open: false }))),
      )
      .when(branch !== "", (panel) =>
        // (a row of its own: a branch's name is long, and the drawer may be narrow)
        panel.child(
          Row.new()
            .flex_none()
            .spacing("xs")
            .inset("sm", "xs").flex_wrap()
            .child(
              Row.new().flex_1().flex_basis(128).min_w_0().overflow_hidden()
                .child(Button.new("ide-checkout").label(branchLabel).icon("worktree").disabled(this.offline.value).tooltip(`${branch} · Branches and checkouts`).size("sm").variant("ghost").on_click(() => void this.checkouts.open(root, name))),
            )
            .when(actions.length > 0, (row) => row.child(Row.new().spacing("xs").flex_wrap().children(actions))),
        ),
      )
      .child(this.navigation(tab, count))
      .child(Divider.new())
      .when(this.offline.value, (panel) => panel.child(note("Not connected: this is how it was.")))
      .children(root ? this.branch.notice() : [])
      .children(root ? [() => [...this.explorer.render(), ...this.outline.render(this.folded.value)], () => this.changed(), () => this.committedThere(), () => this.search.render()][tab]() : [none])
      .children(this.checkouts.render())
      .children(this.explorer.layers())
      .children(this.branch.layers());
    // The work area keeps its minimum even when that squeezes the drawer below its saved width.
    return div().id("ide-area").size_full().on_size_change(({ width }, cx) => {
      const compact = width < 300;
      if (compact === this.compact) return;
      this.compact = compact;
      cx.notify();
    }).child(Panel.new().child(panel));
  }
}
