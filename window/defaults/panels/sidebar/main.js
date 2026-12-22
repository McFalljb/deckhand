// The left column: the open and saved sessions, or the projects with their checkouts and Dry Docks, under
// one filter; and the way to the other pages. The lists are made in model.js.

import { View } from "gpui-kit";
import {
  Badge, Button, Divider, EmptyState, Icon, IconButton, Input, InputState, Panel, Row, ScrollArea, SearchInput, SegmentedControl, Select, SelectState, Stack, StatusPill, Text,
} from "deckhand-ui";
import { command, run, setUi, store, toast, watch } from "deckhand";
import { shallow } from "../../lib/store.js";
import { count, follow, inner, send, short } from "./act.js";
import {
  SORTS, ago, branchOf, gitNotes, harness, isWaiting, machineCommand, matches, placesOf, projectRows, savedId, savedSessions, sessionSections, shownSessions, statusOf, titleOf,
} from "./model.js";

/** The two lists, as `ui.sidebar_tab` names them. */
export const TABS = ["sessions", "projects"];
/** The core's tabs that are about a project: the projects are what goes with them. */
const OF_PROJECTS = new Set(["docks", "tools", "inventory", "project_settings"]);
/** How many projects or saved sessions are drawn at first, and with each "Show more". */
const PAGE = 30;
/** How many saved sessions are under an open project. */
const FEW = 5;

// what of the core's views is drawn: a change of anything else does not draw this again
const SESSIONS = ["current", "global_view", "view", "sort", "show_hidden", "only_running", "only_waiting", "only_pinned", "agent_name", "open", "history", "chat_history"];
const WORKSPACES = ["selected", "machines_enabled", "host", "allowed", "recent_folders", "sort", "items", "can_forget_missing", "machines", "docks"];
const pick = (slice, fields) => Object.fromEntries(fields.map((field) => [field, slice[field]]));

const quiet = (text) => Text.new(text).size("xs").ink("muted");

const toggled = (set, key) => (set.delete(key) ? set : set.add(key));

export default class Sidebar extends View {
  init() {
    this.sessions = watch((s) => pick(s.sessions, SESSIONS), shallow);
    this.workspaces = watch((s) => pick(s.workspaces, WORKSPACES), shallow);
    this.leftTab = watch((s) => s.desk.left_tab);
    this.homeOpen = watch((s) => s.desk.home_open === true);
    this.tab = watch((s) => s.ui.sidebar_tab ?? (OF_PROJECTS.has(s.desk.left_tab) ? "projects" : "sessions"));
    this.core = watch((s) => /** @type {any} */ (s.ui.core)?.detail);
    this.checkouts = watch((s) => s.files?.worktrees); // of the project on screen, as they change
    this.needing = watch((s) => s.attention?.needing_you ?? 0);
    this.unread = watch((s) => ({ atlas: s.atlas.unread, jobs: s.jobs.unread, notifications: s.notifications.unread }), shallow);

    const { sessions, workspaces } = store.getState();
    // the filter is the core's too: what was typed goes there, and what came from elsewhere is shown
    this.text = sessions.filter ?? "";
    this.echoes = [];
    this.search = InputState.new("Filter sessions and projects", this.text);
    this.search.on("change", (_, cx) => this.searched(cx));
    this.search.on("submit", () => this.openFirst());
    follow((s) => s.sessions.filter ?? "", (text) => this.filtered(text));
    follow((s) => s.navigation?.focus_widget === "sidebar_filter", (asked) => asked && this.filterAsked());
    if (store.getState().navigation?.focus_widget === "sidebar_filter") this.filterAsked(); // it opened the left column

    this.sessionSort = SelectState.new(...SORTS, sessions.sort ?? "recent");
    follow((s) => s.sessions.sort ?? "recent", (by) => this.sessionSort.set_value(by));
    this.projectSort = SelectState.new(...SORTS, workspaces.sort ?? "recent");
    follow((s) => s.workspaces.sort ?? "recent", (by) => this.projectSort.set_value(by));

    this.machine = /** @type {"all" | number} */ ("all");
    this.machineChoice = SelectState.new(["all"], ["All machines"], "all");
    this.machinesChanged();
    follow((s) => s.workspaces.machines, () => this.machinesChanged());
    follow((s) => s.workspaces.host, () => this.machinesChanged());

    this.name = InputState.new("Name");
    this.name.on("submit", (_, cx) => this.rename(cx));
    this.path = InputState.new("/path/to/project");
    this.path.on("submit", (_, cx) => this.addProject(cx, this.path.value().trim()));

    this.folded = new Set(["saved"]); // sections, by key
    this.expanded = new Set(); // projects, by id
    this.git = new Map(); // the checkouts of a project that was looked at, by its id
    this.limit = PAGE;
    this.tray = ""; // the row whose actions are shown
    this.renaming = null;
    this.adding = false;
    this.grouped = false;
    this.dense = false;
    /** What Enter in the filter opens. @type {import("deckhand").Command | null} */
    this.first = null;
  }

  /** Changes fields of this view and draws it again. */
  set(cx, fields) {
    Object.assign(this, fields);
    cx.notify();
  }

  // ---- what is kept outside of the store ----

  searched(cx) {
    const text = this.search.value();
    this.set(cx, { limit: PAGE });
    if (text === this.text) return;
    this.text = text;
    this.echoes.push(text);
    send({ type: "set_filter", text });
  }

  /** The core's filter changed: by what was typed here, however late it says so, or by something else. */
  filtered(text) {
    const echo = this.echoes.indexOf(text);
    if (echo >= 0) this.echoes.splice(0, echo + 1);
    else if (text !== this.text) {
      this.text = text;
      this.search.set_value(text);
    }
  }

  /** Filter projects and sessions: the field takes the keyboard. The core's focus goes back, or asking again would change nothing. */
  filterAsked() {
    // not from within a selector
    Promise.resolve().then(() => {
      this.search.focus();
      send({ type: "set_focus", widget: "" });
    });
  }

  machinesChanged() {
    const { machines = [], host } = store.getState().workspaces;
    if (!machines.some((one) => one.no === this.machine) && this.machine !== 0) this.machine = "all";
    this.machineChoice.set_options([
      { value: "all", label: "All machines" },
      { value: "0", label: host || "This machine" },
      ...machines.map((one) => ({ value: String(one.no), label: one.status === "online" ? one.name : `${one.name} (${one.label || one.status})` })),
    ]);
    this.machineChoice.set_value(String(this.machine));
  }

  /** What the lists are made from, for one draw. */
  read() {
    const { machines = [], machines_enabled, items, docks, allowed = {} } = this.workspaces.value;
    const sessions = this.sessions.value;
    const known = [...[...this.git.values()].flat(), ...(this.checkouts.value ?? [])]; // the last of a path wins: the live one
    return {
      sessions,
      places: placesOf(items, docks),
      open: sessions.open ?? [],
      history: sessions.history ?? [],
      chats: sessions.chat_history ?? [],
      hidden: sessions.show_hidden === true,
      query: this.search.value().trim(),
      machines: new Map((machines_enabled ? machines : []).map((one) => [one.no, one])),
      machine: machines_enabled ? this.machine : "all",
      branches: new Map(known.map((one) => [one.path, branchOf(one)])),
      may: (type) => allowed[type] !== false,
    };
  }

  // ---- what is done ----

  show(tab) {
    setUi({ sidebar_tab: tab });
    // the core has a tab of its own for the sessions, and none for the projects
    if (tab === "sessions" && this.leftTab.value !== "sessions") send({ type: "set_left_tab", tab, keep_layout: true });
  }

  openFirst() {
    if (this.text.trim() && this.first) send(this.first);
  }

  clearFilters(cx) {
    this.text = "";
    this.search.set_value("");
    send({ type: "set_filter", text: "", running: false, waiting: false, pinned: false });
    if (this.sessions.value.view === "attention") send({ type: "set_sidebar_view", view: "projects" });
    cx.notify();
  }

  selectProject(cx, project) {
    send({ type: "select_project", project_id: project.id });
    this.look(cx, project);
  }

  /** The picker starts a session in the selected project. */
  async startIn(project) {
    const { ok } = await send({ type: "select_project", project_id: project.id });
    if (ok) setUi({ new_menu_open: true });
  }

  expand(cx, project) {
    toggled(this.expanded, project.id);
    if (this.expanded.has(project.id)) this.look(cx, project);
    cx.notify();
  }

  /** Asks for a project's checkouts. The core says what it knows, and whether git is still running. */
  look(cx, project) {
    if (project.machine || !project.cwd || project.repo === false) return;
    cx.spawn(async (cx) => {
      for (let tries = 0; tries < 20; tries++) {
        const { ok, data } = await command({ type: "list_worktrees", path: project.cwd });
        if (!ok) return;
        this.git.set(project.id, data.worktrees);
        cx.notify();
        if (!data.loading) return;
        await cx.sleep(250);
      }
    });
  }

  /** The checkouts of a project: as they are now for the one on screen, else as they were last asked for. */
  checkoutsOf(project) {
    const live = this.checkouts.value ?? [];
    return live.some((one) => one.path === project.cwd) ? live : (this.git.get(project.id) ?? []);
  }

  addProject(cx, cwd) {
    if (!cwd) return;
    const there = typeof this.machine === "number" && this.machine > 0 ? { machine: this.machine } : {};
    cx.spawn(async (cx) => {
      const { ok } = await send({ type: "add_project", cwd, ...there });
      if (!ok) return;
      this.path.set_value("");
      this.set(cx, { adding: false });
    });
  }

  startRename(cx, key, name, save) {
    this.name.set_value(name);
    this.set(cx, { renaming: { key, save }, tray: "" });
    this.name.focus();
  }

  rename(cx) {
    if (!this.renaming) return;
    send(this.renaming.save(this.name.value().trim()));
    this.set(cx, { renaming: null });
  }

  async copied(request) {
    if ((await send(request)).ok) toast("Copied", "success");
  }

  // ---- parts of a row ----

  /** A heading that folds what is under it. */
  heading(key, title, n, ...actions) {
    const folded = this.folded.has(key);
    return Row.new()
      .spacing("xs")
      .inset("sm", "xs")
      .label(`${title}, ${n}`)
      .on_click((_, cx) => this.set(cx, { folded: toggled(this.folded, key) }))
      .child(Icon.new(folded ? "chevron-right" : "chevron-down").size("sm").ink("muted"))
      .child(Text.new(title).size("xs").weight("semibold").ink("muted"))
      .child(quiet(String(n)).flex_1())
      .children(actions);
  }

  more(key, title) {
    const shown = this.tray === key;
    return IconButton.new(`more-${key}`, "ellipsis", `Actions for ${title}`)
      .size("sm")
      .selected(shown)
      .on_click(inner((cx) => this.set(cx, { tray: shown ? "" : key })));
  }

  /** A row, with its actions under it while they are asked for. An action is `[id, icon, label, does, off?]`. */
  withTray(key, row, actions) {
    if (this.tray !== key) return row;
    const buttons = actions.filter(Boolean).map(([id, icon, label, does, off = false]) =>
      Button.new(`${id}-${key}`)
        .label(label)
        .icon(icon)
        .size("sm")
        .variant(id === "close" ? "danger" : "ghost")
        .disabled(off)
        .on_click((_, cx) => {
          this.set(cx, { tray: "" });
          does(cx);
        }),
    );
    return Stack.new().child(row).child(Row.new().flex_wrap().spacing("xxs").inset("lg", "xs").children(buttons));
  }

  /** The field a row turns into while it is renamed. */
  naming() {
    return Row.new()
      .spacing("xs")
      .inset("sm", "xs")
      .child(Input.new(this.name).label("Name").flex_1().min_w_0())
      .child(IconButton.new("rename-save", "check", "Save the name").on_click((_, cx) => this.rename(cx)))
      .child(IconButton.new("rename-cancel", "close", "Keep the old name").on_click((_, cx) => this.set(cx, { renaming: null })));
  }

  // ---- sessions ----

  /** `under`: what the section it is in says already. */
  sessionRow(at, s, under) {
    const key = `session-${s.id}`;
    if (this.renaming?.key === key) return this.naming();
    const { sessions, places, machines, branches } = at;
    const [host, place, title] = [machines.get(s.machine), places.get(s.project), titleOf(s)];
    const [tone, word] = statusOf(s, !s.machine || host?.status === "online");
    const [icon, runs] = harness(s);
    const current = s.id === sessions.current && !sessions.global_view;
    const branch = branches.get(s.cwd) ?? (s.cwd && s.cwd !== place?.project.cwd ? s.cwd.split("/").findLast(Boolean) : "");
    const about = [host?.name, place?.name !== under && (place?.name ?? "Chats"), branch, s.hidden && "Hidden"].filter(Boolean).join(" · ");
    const sid = s.pi_session_id;
    const first = Row.new()
      .spacing("xs")
      .child(Text.new(title).weight(current || s.unseen ? "medium" : "normal").flex_1())
      .child(StatusPill.new(tone, word))
      .when(this.dense, (line) => line.child(this.more(key, title)));
    const second = Row.new()
      .spacing("xxs")
      .child(quiet(about || runs).flex_1())
      .when(s.comments > 0, (line) => line.child(Badge.new(count(s.comments, "comment")).tone("accent")))
      // the row on screen has its actions at hand; the others have them under "more"
      .when(sid && (current || s.pinned), (line) =>
        line.child(IconButton.new(`pin-${key}`, s.pinned ? "star-fill" : "star", s.pinned ? "Unpin" : "Pin").size("sm").on_click(inner(() => this.pinSession(sid, !s.pinned)))),
      )
      .when(current, (line) => line.child(IconButton.new(`close-${key}`, "close", "Close the session").size("sm").on_click(inner(() => send({ type: "close_session", session: s.id })))))
      .child(this.more(key, title));
    const row = Row.new()
      .spacing("sm")
      .inset("sm", "xs")
      .label(`${title}, ${runs}, ${word}`)
      .selected(current)
      .on_click(() => send({ type: "focus_session", session: s.id }))
      .child(Icon.new(icon).ink(current ? "accent" : "secondary"))
      .child(Stack.new().flex_1().min_w_0().child(first).when(!this.dense, (lines) => lines.child(second)));
    return this.withTray(key, row, this.sessionActions(at, s, key, title));
  }

  pinSession(sid, pinned, index) {
    send({ type: "set_pinned", pi_session_id: sid, pinned, ...(index === undefined ? {} : { index }) });
  }

  sessionActions({ sessions, may }, s, key, title) {
    const sid = s.pi_session_id;
    const file = { project_id: s.project, pi_session_id: sid };
    const known = sid && s.project && !s.machine;
    const onDisk = known && (s.agent !== "claude" || s.transcript);
    const moves = s.pinned && s.pin_index !== undefined ? [["up", "arrow-up", "Move up", s.pin_index - 1], ["down", "arrow-down", "Move down", s.pin_index + 1]] : [];
    return [
      ["focus", "square-terminal", "Open", () => send({ type: "focus_session", session: s.id })],
      sid && [s.pinned ? "unpin" : "pinned", s.pinned ? "star-off" : "star", s.pinned ? "Unpin" : "Pin", () => this.pinSession(sid, !s.pinned)],
      ...moves.filter(([, , , to]) => to >= 0 && to < (s.pin_count ?? Infinity)).map(([id, icon, label, to]) => [id, icon, label, () => this.pinSession(sid, true, to)]),
      sid && !s.machine && (s.agent === "claude" || s.pi_rename) && [
        "rename", "pencil", "Rename",
        (cx) => this.startRename(cx, key, title, (name) => (s.pi_rename ? { type: "pi_rename", pi_session_id: sid, name } : { type: "claude_rename", claude_session_id: sid, title: name })),
      ],
      s.active_tab > 0 && (s.unseen
        ? ["read", "check", "Mark as read", () => send(sid ? { type: "set_unread", pi_session_id: sid, unread: false } : { type: "set_unread", tab_id: s.active_tab, unread: false })]
        : ["unread", "bell", "Mark as unread", () => send({ type: "set_unread", tab_id: s.active_tab, unread: true })]),
      sid && ["hide", s.hidden ? "eye" : "eye-off", s.hidden ? "Show" : "Hide", () => send({ type: "set_hidden", pi_session_id: sid, hidden: !s.hidden })],
      known && ["info", "copy", "Copy session info", () => this.copied({ type: "session_info", ...file, to: "clipboard" }), !may("session_info")],
      known && ["tell", "external-link", `Send to ${sessions.agent_name || "Atlas"}`, () => send({ type: "session_info", ...file, to: "agent" }), !may("session_info")],
      onDisk && ["reveal", "folder-open", "Reveal file", () => send({ type: "reveal", ...file }), !may("reveal")],
      onDisk && ["path", "copy", "Copy path", () => this.copied({ type: "copy_path", ...file }), !may("copy_path")],
      ...(s.handoff ?? []).filter((to) => to.to_project_id > 0).map((to) => [
        `continue-${to.to_project_id}`, "arrow-right", `Continue on ${to.label}`,
        () => send({ type: "pi_handoff", ...file, to_project_id: to.to_project_id, run: to.run, folder: to.folder }), !may("pi_handoff"),
      ]),
      ["restart", "rotate-cw", "Restart", () => send({ type: "restart_session", session: s.id })],
      ["close", "close", "Close", () => send({ type: "close_session", session: s.id })],
    ];
  }

  savedRow({ places, may }, s) {
    const key = `saved-${s.id}`;
    if (this.renaming?.key === key) return this.naming();
    const [place, sid, title] = [places.get(s.project_id), savedId(s), titleOf(s)];
    const [icon, runs] = harness(s);
    const file = { project_id: s.project_id, pi_session_id: sid };
    const resume = () => send({ type: "open_session", ...file });
    const row = Row.new()
      .spacing("sm")
      .inset("sm", "xs")
      .label(`Resume ${title}, ${runs}`)
      .disabled(!!s.gone)
      .on_click(resume)
      .child(Icon.new(icon).ink("muted"))
      .child(Text.new(title).ink("secondary").flex_1())
      .when(!!s.pinned, (line) => line.child(Icon.new("star-fill").size("sm").ink("muted")))
      .child(quiet(s.gone ? "Missing" : [place?.name, ago(s.updated_ts)].filter(Boolean).join(" · ")).max_w("45%").flex_none())
      .child(this.more(key, title));
    return this.withTray(key, row, [
      ["resume", "play", "Resume", resume, !!s.gone],
      [s.pinned ? "unpin" : "pinned", s.pinned ? "star-off" : "star", s.pinned ? "Unpin" : "Pin", () => this.pinSession(sid, !s.pinned)],
      s.record && ["rename", "pencil", "Rename", (cx) => this.startRename(cx, key, title, (name) => ({ type: "claude_rename", claude_session_id: sid, title: name }))],
      ["hide", s.hidden ? "eye" : "eye-off", s.hidden ? "Show" : "Hide", () => send({ type: "set_hidden", pi_session_id: sid, hidden: !s.hidden })],
      !s.gone && ["reveal", "folder-open", "Reveal file", () => send({ type: "reveal", ...file }), !may("reveal")],
      !s.gone && ["path", "copy", "Copy path", () => this.copied({ type: "copy_path", ...file }), !may("copy_path")],
      ...(s.harness === "pi" ? (place?.project.targets ?? []) : []).filter((to) => to.can_continue).map((to) => [
        `continue-${to.project_id}`, "arrow-right", `Continue on ${to.label.replace(/^New session (on )?/, "")}`,
        () => send({ type: "pi_handoff", ...file, to_project_id: to.project_id, run: to.run, folder: to.folder }), !may("pi_handoff"),
      ]),
    ]);
  }

  /** The filters, each one of the core's own. */
  filters({ sessions }) {
    const attention = sessions.view === "attention";
    const chip = (id, label, on, request) => Button.new(`only-${id}`).label(label).size("sm").variant("ghost").selected(on).on_click(() => send(request));
    return Row.new()
      .flex_wrap()
      .spacing("xxs")
      .child(chip("attention", "Needs you", attention, { type: "set_sidebar_view", view: attention ? "projects" : "attention" }))
      .child(chip("running", "Running", !!sessions.only_running, { type: "set_filter", running: !sessions.only_running }))
      .child(chip("waiting", "Waiting", !!sessions.only_waiting, { type: "set_filter", waiting: !sessions.only_waiting }))
      .child(chip("pinned", "Pinned", !!sessions.only_pinned, { type: "set_filter", pinned: !sessions.only_pinned }));
  }

  /** How the sessions are listed. */
  listing({ sessions, hidden }, n) {
    const view = (id, icon, label, on, click) => IconButton.new(id, icon, label).size("sm").selected(on).on_click(click);
    return Row.new()
      .spacing("xxs")
      .child(quiet(count(n, "session")).flex_1())
      .child(Select.new(this.sessionSort).label("Sort sessions").size("sm").w(96).on_change((by) => by !== sessions.sort && send({ type: "set_sort", section: "sessions", by })))
      .child(view("grouped", "gallery-vertical-end", "Group by project", this.grouped, (_, cx) => this.set(cx, { grouped: !this.grouped })))
      .child(view("dense", "menu", "One line for each", this.dense, (_, cx) => this.set(cx, { dense: !this.dense })))
      .child(view("hidden", hidden ? "eye" : "eye-off", hidden ? "Leave out hidden sessions" : "Show hidden sessions", hidden, () => send({ type: "set_filter", show_hidden: !hidden })));
  }

  sessionList(at) {
    const { sessions, places, machines, query, open, hidden } = at;
    const [running, waiting, pinned, attention] = [!!sessions.only_running, !!sessions.only_waiting, !!sessions.only_pinned, sessions.view === "attention"];
    const shown = shownSessions({ ...at, running, waiting, pinned });
    // a saved session neither runs nor waits
    const saved = running || waiting || attention ? [] : savedSessions({ ...at, pinned });
    const sections = sessionSections(shown, { attention, sort: sessions.sort ?? "recent", grouped: this.grouped, places });
    const narrowed = query !== "" || running || waiting || pinned || attention;
    const next = sections[0]?.rows[0];
    this.first = next ? { type: "focus_session", session: next.id } : saved[0] && !saved[0].gone ? { type: "open_session", project_id: saved[0].project_id, pi_session_id: savedId(saved[0]) } : null;

    const list = Stack.new().spacing("sm").inset("xs");
    if (shown.length === 0 && (saved.length === 0 || !narrowed)) list.child(this.noSessions({ narrowed, online: sessions.open !== undefined, some: open.some((s) => !s.home), hidden }));
    for (const { key, title, rows } of sections) {
      const folded = this.folded.has(key);
      list.child(
        Stack.new()
          .spacing("xxs")
          .child(this.heading(key, title, rows.length))
          // what waits for the user is never folded away
          .children(rows.filter((s) => !folded || isWaiting(s)).map((s) => this.sessionRow(at, s, title))),
      );
    }
    if (saved.length > 0) {
      const unfolded = !this.folded.has("saved") || query !== "";
      const part = Stack.new().spacing("xxs").child(this.heading("saved", "History", saved.length));
      if (unfolded) part.children(saved.slice(0, this.limit).map((s) => this.savedRow(at, s))).children(this.showMore(saved.length));
      list.child(part);
    }
    return [
      Stack.new().flex_none().spacing("xs").inset("sm", "none").child(this.filters(at)).child(this.listing(at, shown.length)),
      ...this.machineState(machines.get(/** @type {number} */ (at.machine)), at),
      ScrollArea.new("sessions").child(list),
    ];
  }

  noSessions({ narrowed, online, some, hidden }) {
    const start = Button.new("empty-new").label("New session").icon("plus").variant("primary").on_click(() => setUi({ new_menu_open: true }));
    const clear = Button.new("empty-clear").label("Clear filters").on_click((_, cx) => this.clearFilters(cx));
    const show = Button.new("empty-hidden").label("Show hidden").on_click(() => send({ type: "set_filter", show_hidden: true }));
    const [title, icon, text, action] = !online
      ? ["Waiting for Deckhand", "circle-alert", this.core.value || "The sessions come with its background core.", null]
      : narrowed
        ? ["No matching sessions", "search", "Nothing open or saved fits these filters.", clear]
        : some && !hidden
          ? ["Every session is hidden", "eye-off", "They run on. Show them to get back to them.", show]
          : ["No open sessions", "terminal", "Start an agent in one of your projects.", start];
    return Stack.new().h(200).flex_none().child(EmptyState.new(title).icon(icon).description(text).when(!!action, (empty) => empty.action(action)));
  }

  /** @returns {any[]} */
  showMore(total) {
    if (total <= this.limit) return [];
    return [Button.new("show-more").label(`Show more (${total - this.limit})`).size("sm").variant("ghost").on_click((_, cx) => this.set(cx, { limit: this.limit + PAGE }))];
  }

  // ---- machines ----

  /** The state of the chosen machine, and what gets it on. @returns {any[]} */
  machineState(machine, { may }) {
    if (!machine) return [];
    const request = machineCommand(machine);
    const tone = machine.status === "online" ? "success" : machine.status === "connecting" ? "accent" : "warning";
    return [
      Row.new()
        .flex_none()
        .spacing("xs")
        .inset("sm", "xs")
        .child(StatusPill.new(tone, machine.label || machine.status))
        .child(Stack.new().flex_1())
        .when(!!request, (row) => row.child(Button.new("machine-act").label(machine.action).size("sm").disabled(!may(request.type)).on_click(() => send(request))))
        .child(IconButton.new("machine-settings", "settings-2", "Machine settings").size("sm").on_click(() => run("machines_settings"))),
    ];
  }

  // ---- projects ----

  projectRow(at, row) {
    const { project, dock, name, sessions, needs } = row;
    const key = `project-${project.id}`;
    if (this.renaming?.key === key) return this.naming();
    const { places, machines, history, may } = at;
    const [checkouts, open, selected] = [this.checkoutsOf(project), this.expanded.has(project.id), project.id === this.workspaces.value.selected];
    const own = checkouts.find((one) => one.path === project.cwd);
    const host = machines.get(project.machine);
    const away = !!project.machine && host?.status !== "online";
    const about = own ? [branchOf(own), ...gitNotes(own)] : [project.cwd ?? project.label];
    const first = Row.new()
      .spacing("xs")
      .child(Text.new(name).weight(selected ? "medium" : "normal").flex_1())
      .when(!!project.missing, (line) => line.child(StatusPill.new("danger", "Missing")))
      .when(!!dock, (line) => line.child(IconButton.new(`dock-${key}`, "dry-dock", "Open the Dry Docks").size("sm").on_click(inner(() => setUi({ dry_dock_open: true })))))
      .when(needs > 0, (line) => line.child(Badge.new(`${needs} waiting`).tone("warning")))
      .when(sessions.length > 0, (line) => line.child(Badge.new(String(sessions.length)).tone(selected ? "accent" : "neutral")));
    const second = Row.new()
      .spacing("xxs")
      .when(!!own, (line) => line.child(Icon.new("worktree").size("sm").ink("muted")))
      .child(quiet([host?.name, ...about].filter(Boolean).join(" · ")).ink(own?.dirty > 0 ? "warning" : "muted").flex_1())
      .when(selected || project.pinned, (line) => line.child(IconButton.new(`pin-${key}`, project.pinned ? "star-fill" : "star", project.pinned ? "Unpin" : "Pin").size("sm").on_click(inner(() => this.pinProject(project)))))
      .child(IconButton.new(`new-${key}`, "plus", `New session in ${name}`).size("sm").disabled(away || !!project.missing).on_click(inner(() => this.startIn(project))))
      .child(this.more(key, name));
    const line = Row.new()
      .spacing("xs")
      .inset("xs", "xs")
      .label(name)
      .selected(selected)
      .on_click((_, cx) => this.selectProject(cx, project))
      .child(IconButton.new(`expand-${key}`, open ? "chevron-down" : "chevron-right", open ? "Fold" : "Show sessions and checkouts").size("sm").on_click(inner((cx) => this.expand(cx, project))))
      .child(Icon.new(dock ? "dry-dock" : "folder").ink(selected ? "accent" : "secondary"))
      .child(Stack.new().flex_1().min_w_0().child(first).child(second));
    const target = { project_id: project.id };
    const revision = project.launch_revision ? { launch_revision: project.launch_revision } : {};
    const drawn = this.withTray(key, line, [
      ["start", "plus", "New session", () => this.startIn(project), away || !!project.missing],
      ["pi", "pi", "New pi chat", () => send({ type: "new_chat", ...target, ...revision }), away || !may("new_chat")],
      ["claude", "claude", "New Claude Code session", () => send({ type: "new_claude_session", ...target, ...revision }), away || !may("new_chat")],
      !project.machine && ["files", "folder-open", "Browse files", (cx) => {
        this.selectProject(cx, project);
        setUi({ ide_open: true, ide_tab: "explorer" });
      }],
      [project.pinned ? "unpin" : "pinned", project.pinned ? "star-off" : "star", project.pinned ? "Unpin" : "Pin", () => this.pinProject(project)],
      ["rename", "pencil", "Rename", (cx) => this.startRename(cx, key, project.name ?? "", (text) => ({ type: "rename_project", ...target, name: text }))],
      !project.machine && ["reveal", "folder-open", "Reveal folder", () => send({ type: "reveal", ...target }), !may("reveal")],
      !project.machine && ["path", "copy", "Copy path", () => this.copied({ type: "copy_path", ...target }), !may("copy_path")],
      project.missing
        ? ["forget", "delete", "Forget", () => send({ type: "projects_forget_missing", cwds: [project.cwd] })]
        : ["hide", project.hidden ? "eye" : "eye-off", project.hidden ? "Show in the list" : "Remove from the list", () => send({ type: "set_hidden", ...target, hidden: !project.hidden })],
    ]);
    if (!open) return drawn;
    const saved = savedSessions({ history: history.filter((s) => s.project_id === project.id), chats: [], places, query: "", machine: "all", pinned: false, hidden: at.hidden }).slice(0, FEW);
    const under = [
      ...checkouts.filter((one) => one !== own).map((one) => this.checkoutRow(project, one)),
      ...sessions.map((s) => this.sessionRow(at, s, name)),
      ...saved.map((s) => this.savedRow(at, s)),
    ];
    return Stack.new()
      .child(drawn)
      .child(Stack.new().pl(20).children(under.length > 0 ? under : [Row.new().inset("sm", "xs").child(quiet("No sessions or other checkouts"))]));
  }

  pinProject(project) {
    send({ type: "set_pinned", project_id: project.id, pinned: !project.pinned });
  }

  /** Another checkout of a project's repository. */
  checkoutRow(project, checkout) {
    const { path } = checkout;
    const branch = branchOf(checkout);
    const usable = !checkout.missing && !checkout.bare;
    const notes = [checkout.missing && "missing", checkout.locked && "locked", checkout.merged && "merged", checkout.cleanup, ...gitNotes(checkout)].filter(Boolean).join(" · ");
    const browse = () => {
      send({ type: "files_set_root", path, base: project.cwd });
      setUi({ ide_open: true, ide_tab: "explorer" });
    };
    const cleanUp = (cx) =>
      cx.spawn(async (cx) => {
        await send({ type: "worktree_cleanup", path });
        this.look(cx, project);
      });
    return Row.new()
      .spacing("sm")
      .inset("sm", "xs")
      .label(`Browse ${branch}`)
      .disabled(!usable)
      .on_click(browse)
      .child(Icon.new("worktree").ink("muted"))
      .child(Text.new(branch).size("sm").mono().flex_1())
      .when(notes !== "", (row) => row.child(quiet(notes).ink(checkout.cleanup_error ? "danger" : checkout.dirty > 0 ? "warning" : "muted").flex_none()))
      .when(!!checkout.cleanable, (row) => row.child(IconButton.new(`clean-${project.id}-${path}`, "delete", "Remove the merged worktree and its branch").size("sm").on_click(inner(cleanUp))))
      .when(usable, (row) => row.child(IconButton.new(`work-${project.id}-${path}`, "plus", "New pi session here").size("sm").on_click(inner(() => send({ type: "worktree_session", project_id: project.id, path })))));
  }

  chatsRow(at) {
    const chats = [...at.places.values()].find((place) => place.chats && !place.project.machine);
    if (!chats) return [];
    const open = at.open.filter((s) => !s.home && s.project === chats.project.id).length;
    return [
      Row.new()
        .spacing("sm")
        .inset("sm", "xs")
        .label("Chats")
        .on_click((_, cx) => {
          this.folded.delete("saved");
          this.set(cx, { grouped: true });
          this.show("sessions");
        })
        .child(Icon.new("inbox"))
        .child(Text.new("Chats").flex_1())
        .when(open > 0, (row) => row.child(Badge.new(String(open))))
        .child(IconButton.new("new-chat", "plus", "New chat").size("sm").on_click(inner(() => send({ type: "new_chat", project_id: chats.project.id })))),
    ];
  }

  docksRow({ query }) {
    const docks = (this.workspaces.value.docks ?? []).filter((dock) => matches(query, dock.name, "Dry Docks"));
    if (query && docks.length === 0) return [];
    return [
      Row.new()
        .spacing("sm")
        .inset("sm", "xs")
        .label("Dry Docks")
        .on_click(() => setUi({ dry_dock_open: true }))
        .child(Icon.new("dry-dock"))
        .child(Stack.new().flex_1().min_w_0().child(Text.new("Dry Docks")).child(quiet(docks.map((dock) => dock.name).join(", ") || "One session, folders from several places")))
        .when(docks.length > 0, (row) => row.child(Badge.new(String(docks.length)).tone("accent")))
        .child(Icon.new("chevron-right").size("sm").ink("muted")),
    ];
  }

  addForm({ query }) {
    const recent = (this.workspaces.value.recent_folders ?? []).filter((folder) => folder.path && !folder.missing && matches(query, folder.label, folder.path)).slice(0, FEW);
    return Stack.new()
      .spacing("xs")
      .inset("sm", "xs")
      .child(
        Row.new()
          .spacing("xs")
          .child(Input.new(this.path).label("Folder of the project").flex_1().min_w_0())
          .child(Button.new("add-path").label("Add").variant("primary").on_click((_, cx) => this.addProject(cx, this.path.value().trim())))
          .child(IconButton.new("add-cancel", "close", "Add none").on_click((_, cx) => this.set(cx, { adding: false }))),
      )
      .children(
        recent.map((folder) =>
          Row.new()
            .spacing("sm")
            .inset("sm", "xs")
            .label(`Add ${folder.label}`)
            .on_click((_, cx) => this.addProject(cx, folder.path))
            .child(Icon.new("folder").ink("muted"))
            .child(Text.new(folder.label).flex_none())
            .child(quiet(folder.path).flex_1())
            .child(IconButton.new(`look-${folder.id}`, "folder-open", "Open without adding it").size("sm").on_click(inner(() => send({ type: "open_workspace", path: folder.path })))),
        ),
      );
  }

  projectList(at) {
    const { query, may, machines } = at;
    const { sort, can_forget_missing, items } = this.workspaces.value;
    const rows = projectRows({ ...at, sort });
    this.first = rows[0] ? { type: "select_project", project_id: rows[0].project.id } : null;
    const add = Button.new("empty-add").label("Add project").icon("plus").variant("primary").on_click((_, cx) => this.set(cx, { adding: true }));
    const clear = Button.new("empty-clear").label("Clear filters").on_click((_, cx) => this.clearFilters(cx));
    const list = Stack.new().spacing("xxs").inset("xs");
    if (rows.length === 0) {
      const [title, icon, text, action] = query
        ? ["No matching projects", "search", "No project has these words in its name or folder.", clear]
        : ["No projects", "folder", items ? "Add a folder to start agents in it." : this.core.value || "They come with Deckhand's background core.", items && add];
      list.child(Stack.new().h(200).flex_none().child(EmptyState.new(title).icon(icon).description(text).when(!!action, (empty) => empty.action(action))));
    }
    list
      .children(rows.slice(0, this.limit).map((row) => this.projectRow(at, row)))
      .children(this.showMore(rows.length))
      .child(Divider.new())
      .children(query ? [] : this.chatsRow(at))
      .children(this.docksRow(at));
    return [
      Row.new()
        .flex_none()
        .spacing("xxs")
        .inset("sm", "none")
        .child(quiet(count(rows.length, "project")).flex_1())
        .child(Select.new(this.projectSort).label("Sort projects").size("sm").w(96).on_change((by) => by !== sort && send({ type: "set_sort", section: "projects", by })))
        .child(IconButton.new("hidden", at.hidden ? "eye" : "eye-off", at.hidden ? "Leave out hidden projects" : "Show hidden projects").size("sm").selected(at.hidden).on_click(() => send({ type: "set_filter", show_hidden: !at.hidden })))
        .child(IconButton.new("rescan", "refresh-cw", "Look for projects again").size("sm").on_click(() => send({ type: "rescan" })))
        .child(IconButton.new("add-project", "folder-open", "Add a project").size("sm").selected(this.adding).disabled(!may("add_project")).on_click((_, cx) => this.set(cx, { adding: !this.adding }))),
      ...this.machineState(machines.get(/** @type {number} */ (at.machine)), at),
      ...(this.adding ? [this.addForm(at)] : []),
      ...(can_forget_missing
        ? [
            Row.new()
              .flex_none()
              .spacing("xs")
              .inset("sm", "xs")
              .child(Icon.new("triangle-alert").size("sm").ink("warning"))
              .child(Text.new("Some projects' folders are gone").size("sm").ink("secondary").flex_1())
              .child(Button.new("forget-missing").label("Forget missing").size("sm").on_click(() => send({ type: "projects_forget_missing" }))),
          ]
        : []),
      ScrollArea.new("projects").child(list),
    ];
  }

  // ---- the frame ----

  header({ open, machines }, tab) {
    const needing = this.needing.value;
    return Stack.new()
      .flex_none()
      .spacing("sm")
      .inset("sm")
      .child(
        Row.new()
          .spacing("sm")
          .child(Icon.new("deckhand").ink("accent"))
          .child(Text.new("Deckhand").weight("semibold").flex_1())
          .child(IconButton.new("new", "plus", "New session").on_click(() => setUi({ new_menu_open: true }))),
      )
      .when(machines.size > 0, (header) =>
        header.child(Select.new(this.machineChoice).label("Machine").on_change((no, cx) => this.set(cx, { machine: no === "all" ? "all" : Number(no), limit: PAGE }))),
      )
      .child(SegmentedControl.new("tab", ["Sessions", "Projects"]).index(TABS.indexOf(tab)).on_select((index) => this.show(TABS[index])))
      .child(SearchInput.new(this.search).label("Filter sessions and projects"))
      .when(needing > 0, (header) =>
        header.child(
          Row.new()
            .spacing("xs")
            .child(StatusPill.new("warning", needing === 1 ? "1 needs you" : `${needing} need you`))
            .child(Stack.new().flex_1())
            .when(open.some((s) => s.unseen), (row) => row.child(IconButton.new("all-read", "circle-check", "Mark all as read").size("sm").on_click(() => send({ type: "mark_all_read" }))))
            .child(Button.new("next-needing").label("Next").size("sm").on_click(() => send({ type: "next_needing_you" }))),
        ),
      );
  }

  footer() {
    const [leftTab, home, unread] = [this.leftTab.value, this.homeOpen.value, this.unread.value];
    const page = (tab) => () => send({ type: "set_left_tab", tab, keep_layout: true });
    /** @type {[string, string, string, boolean, () => void, number?][]} */
    const pages = [
      ["home", "layout-dashboard", "Home", !home && !this.sessions.value.current, () => send({ type: "show_no_session" })],
      ["atlas", "bot", this.sessions.value.agent_name || "Atlas", home, () => send({ type: "set_home", open: !home }), unread.atlas],
      ["jobs", "calendar", "Jobs", leftTab === "all_jobs", page("all_jobs"), unread.jobs],
      ["notifications", "bell", "Notifications", false, () => run("notifications"), unread.notifications],
      ["mods", "palette", "Mods", leftTab === "mods", page("mods")],
      ["services", "network", "Services", leftTab === "services", page("services")],
      ["usage", "chart-pie", "Usage", false, () => run("usage_page")],
      ["settings", "settings", "Settings", false, () => run("settings")],
    ];
    return Row.new()
      .flex_none()
      .flex_wrap()
      .justify("between")
      .inset("sm", "xs")
      .children(
        pages.map(([id, icon, label, on, go, n]) =>
          Row.new()
            .child(IconButton.new(`page-${id}`, icon, n > 0 ? `${label}, ${n} unread` : label).size("sm").selected(on).on_click(go))
            .when(n > 0, (item) => item.child(Badge.new(short(n)).tone("accent"))),
        ),
      );
  }

  render() {
    const at = this.read();
    const tab = this.tab.value === "projects" ? "projects" : "sessions";
    return Panel.new()
      .child(this.header(at, tab))
      .children(tab === "projects" ? this.projectList(at) : this.sessionList(at))
      .child(Divider.new())
      .child(this.footer());
  }
}
