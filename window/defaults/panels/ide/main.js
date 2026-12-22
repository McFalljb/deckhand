// The IDE drawer: the files of the checkout on screen, its changes, and a search through it. The core
// reads the files and runs git; this draws what it says and sends what the user asks for.
// `ui.ide_open` shows it (layouts/main.json), `ui.ide_tab` is its tab.

import { View } from "gpui-kit";
import {
  Badge, Button, Checkbox, Divider, EmptyState, HighlightedText, Icon, IconButton, Input, InputState, Panel, Row, ScrollArea, SearchInput, Section, Stack, StatusPill, Switch, Tabs, Text, TextArea,
  TextAreaState,
} from "deckhand-ui";
import { command, setUi, toast, watch } from "deckhand";
import { shallow, store } from "../../lib/store.js";
import { TABS, changeGroups, checkout, excerpt, fileIcon, hitsByFile, repoRoot, searchPlan, statusBadge, statusByPath, uncommitted } from "./model.js";

/** How often git's word is asked for while no Changes tab has the core say it by itself. */
const ASK_EVERY = 4000;
/** After the last key, before a search or a filter goes to the core. */
const TYPING = 180;
/** The core takes a filter of this many bytes. */
const FILTER_MAX = 200;
const DIFF_LINES = 160;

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
    this.leftTab = watch((s) => s.desk.left_tab);
    // Moves when the drawer opens and when its search is asked for again. The openings are counted here:
    // while it is closed nothing of it is drawn, so no draw sees that it was.
    let [open, times] = [false, 0];
    this.called = watch((s) => {
      if (s.ui.ide_open === true && !open) times++;
      open = s.ui.ide_open === true;
      return `${times} ${s.ui.ide_search_focus ?? 0}`;
    });

    this.filter = InputState.new("Filter files");
    this.filter.on("change", (_, cx) => this.typed(cx, "filter", () => this.sendFilter()));

    /** What `changes_list` last said of `this.at`: shown while the core does not stream it. */
    this.listed = { root: "", files: [], error: "", loading: false };
    this.asking = false;
    this.busy = ""; // the change git works on: "stage src/a.rs", "commit"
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

  /** Runs `after` once the typing stops. */
  typed(cx, what, after) {
    this.waiting[what]?.cancel();
    this.waiting[what] = cx.timer.after(TYPING, after);
    cx.notify();
  }

  // ---- git ----

  /** Has git's word on the checkout read, while this shows it and no Changes tab streams it. */
  async ask() {
    const { root } = this.at.value;
    const { ide_open, ide_tab } = store.getState().ui;
    if (this.asking || !ide_open || !root || ide_tab === "search" || this.streamed()) return;
    this.asking = true;
    // (a folder that is no repository is refused: that is not worth a message every time)
    const { ok, data, error = "" } = await command({ type: "changes_list", path: root });
    this.asking = false;
    const files = ok ? data.files ?? [] : [];
    const listed = { root, files: ok && data.loading && files.length === 0 ? this.of(root) : files, error: ok ? data.error ?? "" : error, loading: ok && data.loading === true };
    if (JSON.stringify(listed) !== JSON.stringify(this.listed)) {
      this.listed = listed;
      this.cx.notify();
    }
    if (listed.loading) this.cx.timer.after(400, () => this.ask());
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
    return { files: uncommitted(said.files), loading: said.loading === true, error: said.error ?? "" };
  }

  /** This checkout's Changes tab, which every change is made through. `front`: it has to be the tab on screen. */
  async changesTab(front) {
    const { repos = [], selected } = this.files.value?.changes ?? {};
    const open = repos.find((repo) => repo.root === this.repo())?.tab_id;
    if (open && (!front || open === selected)) return open;
    const { ok, created_id } = await send({ type: "changes_open", path: this.at.value.root });
    return ok ? created_id : 0;
  }

  /** Has the file's diff read, and its Changes tab in front to show it. `staged` picks the half of a partly staged file. */
  async select(file, staged) {
    const tab_id = await this.changesTab(true);
    if (tab_id) await send({ type: "changes_select", tab_id, path: file.path, scope: file.scope, status: file.status, staged });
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

  // ---- files ----

  sendFilter() {
    let text = this.filter.value().trim();
    while (new TextEncoder().encode(text).length > FILTER_MAX) text = text.slice(0, -1);
    send({ type: "set_files_filter", text });
  }

  open(path, line) {
    send(line ? { type: "open_file", path, line } : { type: "open_file", path, preview: true });
  }

  /** The files again: their page of the core, and git's word on them. */
  refresh() {
    send({ type: "explorer_page", page: this.files.value?.page ?? 0 });
    this.ask();
  }

  fileRow(file, status) {
    const { path, rel, name, dir, expanded, ignored, error, more, preview_tab } = file;
    if (more) return Row.new().inset("md", "xs").child(muted(`${more} more: filter to find them`));
    const filtering = this.files.value.filter !== "";
    const depth = filtering ? 0 : rel.split("/").length - 1;
    const [tone, letter] = status === undefined || status === "folder" ? [] : statusBadge(status);
    return Row.new()
      .spacing("xs")
      .inset("sm", "xxs")
      .label(dir ? `${name}, folder` : name)
      .selected(preview_tab !== undefined)
      .on_click(() => void (dir ? send({ type: "files_expand", path, expanded: !expanded }) : this.open(path)))
      .child(Stack.new().w(depth * 12).flex_none())
      .child(Icon.new(expanded ? "chevron-down" : "chevron-right").size("sm").ink("muted").opacity(dir ? 1 : 0))
      .child(Icon.new(fileIcon(file)).size("sm").ink(ignored ? "muted" : dir ? "accent" : "secondary"))
      .child(Text.new(filtering ? rel : name).size("sm").ink(ignored ? "muted" : "primary").flex_1().min_w_0().truncate())
      .when(error, (row) => row.child(Text.new(error).size("xs").ink("danger")))
      .when(status === "folder", (row) => row.child(Icon.new("asterisk").size("sm").ink("warning")))
      .when(letter, (row) => row.child(Badge.new(letter).tone(tone)));
  }

  explorer() {
    const files = this.files.value ?? {};
    const { root } = this.at.value;
    const rows = (files.visible ?? []).filter((file) => file.rel !== "" || file.more);
    const { page = 0, pages = 0 } = files;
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
            .child(IconButton.new("files-collapse", "folder-closed", "Collapse all folders").size("sm").on_click(() => void send({ type: "files_collapse_all", root })))
            .child(IconButton.new("files-refresh", "refresh-cw", "Refresh").size("sm").loading(this.listed.loading).on_click(() => this.refresh())),
        )
        .child(Switch.new("files-ignored").label("Show ignored").checked(files.hide_ignored !== true).on_change((on) => void send({ type: "set_files_hide_ignored", hide: !on }))),
      this.leftTab.value !== "files"
        ? // the core lists files for its own Files tab only
          EmptyState.new("The file tree is not on")
            .icon("folder")
            .action(Button.new("files-show").label("Show files").on_click(() => void send({ type: "set_left_tab", tab: "files", keep_layout: true })))
        : rows.length > 0
          ? ScrollArea.new("files").flex_1().min_h_0().children(rows.map((file) => this.fileRow(file, status.get(file.rel))))
          : files.loading || files.filter_pending
            ? EmptyState.new("Reading the files…").icon("folder")
            : files.filter
              ? EmptyState.new(`No file matches “${files.filter}”`).icon("search")
              : EmptyState.new("No files here").icon("folder").description(files.hide_ignored ? "Ignored files are hidden." : ""),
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

  changeRow(group, file) {
    const [tone, letter] = statusBadge(file.status);
    const key = `${group}:${file.status}:${file.path}`;
    const { path, status } = file;
    const act = (id, icon, label, what, request) =>
      IconButton.new(`${id}:${key}`, icon, `${label} ${path}`)
        .size("sm")
        .disabled(this.busy !== "")
        .loading(this.busy === `${what} ${key}`)
        .on_click((_, cx) => {
          cx.stop_propagation(); // the row under it opens the diff
          this.git(`${what} ${key}`, { ...request, path, status });
        });
    const [name, ...folders] = path.replace(/\/$/, "").split("/").reverse();
    const selected = file.selected === true && (!(file.staged && file.unstaged) || file.showing_staged === (group === "staged"));
    return Row.new()
      .spacing("xs")
      .inset("xs", "xxs")
      .label(path)
      .selected(selected)
      .on_click(() => void this.select(file, group === "staged"))
      .child(Badge.new(letter).tone(tone))
      .child(Text.new(name).size("sm").flex_none())
      .child(muted(folders.reverse().join("/")).flex_1().min_w_0().truncate())
      .when(file.added >= 0 && !file.binary, (row) => row.child(Text.new(`+${file.added}`).size("xs").ink("success").mono()))
      .when(file.removed >= 0 && !file.binary, (row) => row.child(Text.new(`-${file.removed}`).size("xs").ink("danger").mono()))
      .when(group === "staged", (row) => row.child(act("unstage", "minus", "Unstage", "unstage", { type: "changes_unstage" })))
      .when(group !== "staged", (row) =>
        row.child(act("revert", "undo-2", "Revert", "revert", { type: "changes_discard" })).child(act("stage", "plus", "Stage", "stage", { type: "changes_stage" })),
      );
  }

  /** The chosen file's diff, as far as a drawer shows it. */
  diff(file) {
    const { path, status } = file;
    const lines = (file.diff ?? "").split("\n").filter((line) => !/^(diff --git|index |--- |\+\+\+ )/.test(line));
    const said = file.diff_loading ? "Reading the diff…" : file.binary ? "A binary file." : file.credential ? "A credentials file is not shown." : file.diff_notice || (file.diff ? "" : "Nothing to show.");
    const ink = (line) => (line.startsWith("@@") ? "info" : line.startsWith("+") ? "success" : line.startsWith("-") ? "danger" : "secondary");
    return Stack.new()
      .flex_none()
      .h("40%")
      .child(Divider.new())
      .child(
        Row.new()
          .flex_none()
          .spacing("sm")
          .inset("md", "xs")
          .child(Text.new(path).size("sm").weight("medium").flex_1().min_w_0().truncate())
          .when(status !== "D", (row) => row.child(Button.new("diff-open").label("Open diff").size("sm").variant("ghost").on_click(() => void this.openDiff(path)))),
      )
      .child(
        ScrollArea.new("diff")
          .flex_1()
          .min_h_0()
          .child(
            Stack.new()
              .inset("md", "xs")
              .children(lines.slice(0, DIFF_LINES).map((line) => Text.new(line || " ").size("xs").mono().ink(ink(line)).truncate()))
              .when(said, (stack) => stack.child(note(said)))
              .when(lines.length > DIFF_LINES, (stack) => stack.child(note(`${lines.length - DIFF_LINES} more lines: open the diff to see them.`))),
          ),
      );
  }

  /** The file against HEAD, in the native diff editor. */
  async openDiff(path) {
    const { ok, created_id } = await send({ type: "open_file", path: `${this.repo()}/${path}`, preview: true });
    if (ok) await send({ type: "diff_file", tab_id: created_id, against: "head" });
  }

  changed() {
    const { files, loading, error } = this.changes();
    const groups = changeGroups(files).filter((group) => group.files.length > 0);
    const staged = files.filter((file) => file.staged).length;
    const chosen = files.find((file) => file.selected);
    const message = this.message.value().trim();
    const committing = this.busy === "commit";
    if (error) return [EmptyState.new("No changes to show").icon("worktree").description(error)];
    return [
      groups.length > 0
        ? ScrollArea.new("changes")
            .flex_1()
            .min_h_0()
            .child(Stack.new().spacing("md").inset("sm").children(groups.map((group) => Section.new(group.title).count(group.files.length).spacing("none").children(group.files.map((file) => this.changeRow(group.id, file))))))
        : EmptyState.new(loading ? "Reading the changes…" : "No changes").icon("worktree").description(loading ? "" : "Everything here is committed."),
      ...(chosen ? [this.diff(chosen)] : []),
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
    if (this.seen?.root === root && this.seen.tab === tab && this.seen.called === called) return;
    const moved = this.seen !== undefined && this.seen.root !== root;
    this.seen = { root, tab, called };
    Promise.resolve().then(() => {
      if (tab === "search") this.query.focus();
      if (moved) {
        this.asked = ""; // the core let its search go with the checkout
        this.search();
      }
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
          .when(branch, (row) => row.child(StatusPill.new("neutral", branch)))
          .child(Stack.new().flex_1())
          .child(IconButton.new("ide-close", "close", "Close the IDE").size("sm").on_click(() => setUi({ ide_open: false }))),
      )
      .child(Stack.new().flex_none().inset("md", "none").child(Tabs.new("ide-tabs", ["Explorer", count > 0 ? `Changes ${count}` : "Changes", "Search"]).index(tab).on_select((index) => setUi({ ide_tab: TABS[index] }))))
      .child(Divider.new())
      .children(root ? [this.explorer, this.changed, this.found][tab].call(this) : [none]);
  }
}
