// The IDE drawer: the files of the checkout on screen, its changes, and a search through it. The core
// reads the files and runs git; this draws what it says and sends what the user asks for.
// `ui.ide_open` shows it (layouts/main.json), `ui.ide_tab` is its tab.

import { View, div } from "gpui-kit";
import {
  Badge, Button, Checkbox, Divider, EmptyState, HighlightedText, Icon, IconButton, Input, InputState, Panel, Row, ScrollArea, SearchInput, Section, Stack, Tabs, Text, TextArea, TextAreaState,
} from "deckhand-ui";
import { command, setUi, toast, watch } from "deckhand";
import { shallow, store } from "../../lib/store.js";
import { Checkouts } from "./checkouts.js";
import { Explorer, fileTab } from "./explorer.js";
import { TABS, changeGroups, changeRows, checkout, excerpt, fileIcon, findChange, hitsByFile, onDisk, repoRoot, searchPlan, sessionHere, sessionOn, statusBadge, uncommitted } from "./model.js";

/** How often git's word is asked for while no Changes tab has the core say it by itself. */
const ASK_EVERY = 4000;
/** After the last key, before a search or a filter goes to the core. */
const TYPING = 180;
/** As wide as the widest of git's letters: the names under each other start at one place. */
const LETTER = 22;
/**
 * Sends a command and says why when the core refuses it. What the core wants confirmed it asks itself.
 * The types are of the last released commands; docs/PROTOCOL.md has those since (`changes_select`,
 * `search_project`).
 * A handler that calls this answers nothing (`void`): the window refuses a promise from one.
 * @param {{ type: string; [argument: string]: unknown }} request
 */
async function send(request) {
  const result = await command(/** @type {any} */ (request));
  if (!result.ok && !result.needs_confirmation) toast(result.error || "The core refused it", "danger");
  return result;
}

const UNREAD = Object.freeze({ files: [], loading: true, error: "" });

const muted = (text) => Text.new(text).size("sm").ink("muted");
const note = (text) => muted(text).wrap();

export default class Ide extends View {
  init(_, cx) {
    this.cx = cx; // good across an `await`, which a handler's is not
    this.at = watch(checkout, shallow);
    this.tab = watch((s) => Math.max(0, TABS.indexOf(String(s.ui.ide_tab))));
    this.files = watch((s) => s.files);
    this.checkouts = new Checkouts(send);
    this.explorer = new Explorer(cx, { send, root: () => this.at.value.root, repo: () => this.repo(), changed: () => this.said().files, ask: () => void this.ask() });
    // the file in front, while the Explorer follows it, and what the window's own actions ask of it
    this.front = watch((s) => (s.ui.ide_open === true && s.ui.ide_follow === true ? fileTab(s) : 0));
    this.wish = watch((s) => JSON.stringify(s.ui.explorer_ask ?? "")); // (its text: `ui` is another object after every change)
    // Moves when the drawer opens and when its search is asked for again. The openings are counted here:
    // while it is closed nothing of it is drawn, so no draw sees that it was.
    let [open, times, shown, session] = [false, 0, "", sessionOn(store.getState())];
    this.called = watch((s) => {
      const { ide_open, ide_root } = s.ui;
      const now = `${ide_open === true} ${checkout(s).root}`;
      // a menu is of one checkout, and so is a name that is being written, while the drawer is open
      if (now !== shown) {
        this.checkouts.leave();
        this.explorer.dropNaming();
      }
      const moved = sessionOn(s) !== session;
      [shown, session] = [now, sessionOn(s)];
      if (ide_root && (ide_open !== true || moved)) this.letGo(ide_root, moved);
      if (s.ui.ide_open === true && !open) times++;
      open = s.ui.ide_open === true;
      return `${times} ${s.ui.ide_search_focus ?? 0}`;
    });

    /** What `changes_list` last said of `this.at`: shown while the core does not stream it. */
    this.listed = { root: "", files: [], error: "", loading: false };
    this.asking = false;
    this.busy = ""; // the change git works on: "stage src/a.rs", "commit"
    this.keys = cx.focus_handle(); // of the list of changes: its arrow keys
    /**
     * The change on its way to the big area: `{ path, staged }`, and once the core took it, `before`: the
     * view of then. Each later one says itself which change is there.
     */
    this.choosing = null;
    /** The one chosen last, and its place in the list: the arrow keys go on from it. */
    this.chosen = { path: "", staged: false, index: 0 };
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
    if (files && ide_open && !["changes", "search"].includes(String(ide_tab))) void this.explorer.refresh();
    if (this.asking || !ide_open || !root || ide_tab === "search" || this.streamed()) return;
    this.asking = true;
    // (a folder that is no repository is refused: that is not worth a message every time)
    const { ok, data, error = "" } = await command({ type: "changes_list", path: root });
    this.asking = false;
    const changed = ok ? data.files ?? [] : [];
    const listed = { root, files: ok && data.loading && changed.length === 0 ? this.of(root) : changed, error: ok ? data.error ?? "" : error, loading: ok && data.loading === true };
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

  /** Git's word on this checkout, as far as there is one. */
  said() {
    return this.streamed() ?? (this.listed.root === this.at.value.root ? this.listed : UNREAD);
  }

  changes() {
    const said = this.said();
    return { files: uncommitted(said.files), loading: said.loading === true, error: said.error ?? "" };
  }

  /** This checkout's Changes tab, which every change is made through. `front`: it has to be the tab on screen. */
  async changesTab(front, path = "") {
    const { repos = [], selected } = this.files.value?.changes ?? {};
    const open = repos.find((repo) => repo.root === this.repo())?.tab_id;
    if (open && (!front || open === selected)) return open;
    const { root } = this.at.value;
    const opener = sessionHere(store.getState()) ? "" : this.opener(path);
    const file = opener ? await send({ type: "open_file", path: opener, preview: true }) : null;
    if (file && !file.ok) return 0;
    const { ok, created_id } = await send({ type: "changes_open", path: root });
    if (file) void send({ type: "close_tab", tab_id: file.created_id });
    return ok ? created_id : 0;
  }

  /**
   * A tab is in a session, and a folder that is only looked at has none. The core makes it one when a file
   * of it is opened, so a changed one is, until the Changes tab is there: this one, or another if it is gone.
   */
  opener(path) {
    const files = this.changes().files.filter(onDisk);
    const file = files.find((one) => one.path === path) ?? files[0];
    return file ? `${this.repo() || this.at.value.root}/${file.path}` : "";
  }

  /** Shows a change in the big area, and leaves the keyboard in the list. Of several asked for at once the last is shown. */
  async select({ file, staged, index }) {
    const { path, scope, status } = file;
    const mine = { path, staged };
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

  /** The arrow keys go through the changes, and Enter shows the one chosen last again. */
  changeKey({ keystroke }, cx) {
    const by = { up: -1, down: 1, enter: 0 }[keystroke];
    // (Enter on a button of a row is the button's)
    if (by === undefined || (by === 0 && !this.keys.is_focused())) return;
    cx.stop_propagation();
    const rows = changeRows(this.changes().files);
    const at = findChange(rows, this.chosen);
    // one that is gone left its place to the next
    const to = at ? at.index + by : this.chosen.index;
    const row = rows[Math.min(Math.max(to, 0), rows.length - 1)];
    if (row && (row !== at || by === 0)) void this.select(row);
  }

  /** Has git do one thing at a time; the answer comes when it is done. Whether it was. */
  async git(what, request) {
    if (this.busy) return false;
    this.busy = what;
    this.cx.notify();
    const tab_id = await this.changesTab(false);
    const done = tab_id ? (await send({ ...request, tab_id })).ok : false;
    this.busy = "";
    this.cx.notify();
    this.ask();
    return done;
  }

  /** A hook may refuse it: the message goes only when it is in. */
  async commit() {
    if (await this.git("commit", { type: "changes_commit", message: this.message.value().trim() })) this.message.set_value("");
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
      .when(group !== "staged", (row) =>
        row.child(act("revert", "undo-2", "Revert", "revert", { type: "changes_discard" })).child(act("stage", "plus", "Stage", "stage", { type: "changes_stage" })),
      );
  }

  /** The changes under the titles of their groups, with the one that is in the big area marked. @returns {any} */
  changeList(files) {
    const rows = changeRows(files);
    const shown = files.find((file) => file.selected);
    const { choosing } = this;
    const coming = choosing && (!("before" in choosing) || choosing.before === this.files.value?.changes) ? choosing : null;
    const chosen = findChange(rows, coming ?? (shown && { path: shown.path, staged: shown.showing_staged === true }));
    const drawn = [];
    let reveal = -1;
    for (const group of changeGroups(files)) {
      if (group.files.length === 0) continue;
      drawn.push(Stack.new().inset("sm", "none").child(Section.new(group.title).count(group.files.length)));
      for (const row of rows.filter((one) => one.group === group.id)) {
        if (row === chosen) reveal = drawn.length;
        drawn.push(this.changeRow(row, row === chosen));
      }
    }
    const list = div().flex_1().min_h_0().w_full().track_focus(this.keys).tab_index(0);
    list.on_key_down((event, cx) => this.changeKey(event, cx));
    return list.child(ScrollArea.new("changes").reveal(reveal).children(drawn));
  }

  changed() {
    const { files, loading, error } = this.changes();
    const staged = files.filter((file) => file.staged).length;
    const message = this.message.value().trim();
    const committing = this.busy === "commit";
    if (error) return [EmptyState.new("No changes to show").icon("worktree").description(error)];
    return [
      files.length > 0
        ? this.changeList(files)
        : EmptyState.new(loading ? "Reading the changes…" : "No changes").icon("worktree").description(loading ? "" : "Everything here is committed."),
      Divider.new(),
      Stack.new()
        .flex_none()
        .spacing("sm")
        .inset("md")
        .child(TextArea.new(this.message).label("Commit message").height(64).disabled(committing))
        .child(
          Row.new()
            .justify("between")
            .child(muted(staged > 0 ? `${staged} staged` : "Nothing staged"))
            .child(Button.new("commit").label("Commit").icon("check").variant("primary").loading(committing).disabled(staged === 0 || message === "" || this.busy !== "").on_click(() => void this.commit())),
        ),
    ];
  }

  // ---- search ----

  open(path, line) {
    void send({ type: "open_file", path, line });
  }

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
    const [front, wish] = [this.front.value, this.wish.value];
    const { seen } = this;
    if (seen?.root === root && seen.tab === tab && seen.called === called && seen.front === front && seen.wish === wish) return;
    const moved = seen !== undefined && seen.root !== root;
    this.seen = { root, tab, called, front, wish };
    // By a timer, which is this view's. What a promise does is done with whichever panel was drawn first, and
    // what an answer draws again is then that one.
    this.cx.timer.after(0, () => {
      if (tab === "search") this.query.focus();
      if (moved) {
        this.asked = ""; // the core let its search go with the checkout
        this.search();
      }
      const { what } = JSON.parse(wish);
      if (what && wish !== seen?.wish) {
        setUi({ explorer_ask: null }); // it is asked once
        this.explorer.asked(what);
      }
      else if (front && front !== seen?.front && tab === "tree") void this.explorer.revealActive(true);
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
      .children(root ? [() => this.explorer.render(), this.changed, this.found][tab].call(this) : [none])
      .children(this.checkouts.render())
      .children(this.explorer.layers());
  }
}
