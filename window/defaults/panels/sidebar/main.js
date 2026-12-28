// The left column. Open it is the Bridge: the way to something new, the sessions or the projects under one
// filter, and the other pages below them. Shut it is a rail of icons. The lists are made in model.js, what
// the menus offer in menus.js, and the dialogs are in dialogs.js.

import { Background, View, div } from "gpui-kit";
import { Area, Badge, BrandMark, Button, CommandPalette, Divider, DropArea, EmptyState, FormModal, Icon, IconButton, InputState, OverlayState, PaletteState, Panel, Row, ScrollArea, SearchInput, SegmentedControl, Stack, StatusPill, Text, Tooltip } from "deckhand-ui";
import { run, setUi, store, watch } from "deckhand";
import { shallow } from "../../lib/store.js";
import { browse, count, follow, inner, lookAt, send, short, startIn } from "./act.js";
import { Info, Prompt } from "./dialogs.js";
import { approvalsOf } from "../modals/agents.js";
import { folderMenu, kindFilter, machineMenu, newFolder, newMenu, newProject, projectMenu, projectsFilter, savedMenu, sessionMenu, sessionsFilter } from "./menus.js";
import {
  FILTERS, KINDS, NO_FILTER, ago, branchOf, filterLabel, gitNotes, groupsOf, harness, isAsking, isNarrowed, isUrgent, isWaiting, machineCommand, machineIcon, machineTone, machineTree, markOf, needsUser,
  placesOf, projectCount, projectRows, ranked, savedId, savedSessions, sessionKey, shownSessions, statusOf, titleOf,
} from "./model.js";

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

/** The numbers beside the pages, and what is wrong there. @param {any} state */
function numbersOf({ attention, notifications, jobs, tabs, atlas, services }) {
  const mods = (atlas.mods?.items ?? []).filter((mod) => !mod.archived);
  const having = (status) => (services?.items ?? []).filter((one) => one.status === status).length;
  return {
    needing: attention?.needing_you ?? 0,
    inbox: attention?.inbox_pending ?? 0,
    unread: notifications.unread ?? 0,
    approvals: approvalsOf({ tabs }),
    jobs: jobs.items?.length ?? tabs?.job_count ?? 0,
    jobsUnread: jobs.unread ?? 0,
    mods: mods.length,
    modsNeed: mods.filter((mod) => mod.needs_you).length,
    running: having("running"),
    failed: having("failed"),
  };
}

/** The filter of the chats or the Dry Docks of a machine, until it is set. */
const KIND_FILTER = Object.freeze({ ...NO_FILTER, sort: "recent" });

/** What the search modal scopes results to. */
const SEARCH_SCOPES = ["All", "Open", "Projects", "Saved", "Chats"];

const quiet = (text) => Text.new(text).size("xs").ink("muted");
/** The Dry Docks' own green, wherever they are named. */
const dockIcon = () => Area.new("dock").flex_none().child(Icon.new("dry-dock").ink("accent"));
/** What the bell says: what is unread, and what agents wrote to each other that waits for the user's word. */
const bellTip = ({ unread, approvals }) => ["Notifications", unread > 0 && `${unread} unread`, approvals > 0 && `${approvals} to approve`].filter(Boolean).join(", ");
const needYou = (n) => (n === 1 ? "1 needs you" : `${n} need you`);
/** What is under a heading of the tree, along a line that starts at its chevron. */
const nest = (...children) =>
  Row.new()
    .align("stretch")
    .child(Stack.new().w(14).flex_none())
    .child(Divider.new().vertical())
    .child(Stack.new().flex_1().min_w_0().spacing("xxs").children(children));
const toggled = (set, key) => (set.delete(key) ? set : set.add(key));

export default class Sidebar extends View {
  init() {
    this.sessions = watch((s) => pick(s.sessions, SESSIONS), shallow);
    this.workspaces = watch((s) => pick(s.workspaces, WORKSPACES), shallow);
    this.open = watch((s) => s.desk.left_open === true); // as the layout has it: until the core says so there is room for the rail only
    this.compact = watch((s) => (s.desk.left_width ?? 280) < 240);
    this.lights = watch((s) => Number(s.ui.traffic_lights) || 0);
    this.withName = false;
    this.leftTab = watch((s) => s.desk.left_tab);
    this.homeOpen = watch((s) => s.desk.home_open === true);
    this.noPi = watch((s) => (s.settings.harnesses ?? []).some((one) => one.id === "pi" && !one.installed)); // Atlas is a pi
    this.tab = watch((s) => s.ui.sidebar_tab ?? (OF_PROJECTS.has(s.desk.left_tab) ? "projects" : "sessions"));
    this.core = watch((s) => /** @type {any} */ (s.ui.core)?.detail);
    this.checkouts = watch((s) => s.files?.worktrees); // of the project on screen, as they change
    this.linked = watch((s) => /** @type {any} */ (s.settings).machines?.items); // why a machine is not there
    this.numbers = watch(numbersOf, shallow);

    // the search modal: one place to search and filter sessions, projects, saved sessions and chats
    this.text = store.getState().sessions.filter ?? "";
    this.echoes = [];
    this.searchModal = OverlayState.new("modal");
    this.searchScope = 0; // index into SEARCH_SCOPES
    this.searchOnly = NO_FILTER; // of what it finds alone: the lists behind it have filters of their own
    this.search = InputState.new("Search sessions, projects and chats…", this.text);
    this.search.on("change", (_, cx) => this.searched(cx));
    this.search.on("submit", () => this.openFirst());
    follow((s) => s.sessions.filter ?? "", (text) => this.filtered(text));
    follow((s) => s.navigation?.focus_widget === "sidebar_filter", (asked) => asked && this.filterAsked());
    if (store.getState().navigation?.focus_widget === "sidebar_filter") this.filterAsked(); // it opened the left column

    this.menu = PaletteState.new();
    /** What the menu on screen offers. @type {ReturnType<typeof import("./menus.js").under>} */
    this.entries = [];
    this.prompt = new Prompt();
    this.info = new Info();

    this.folded = new Set(); // machines, sections and groups, by key
    /** The filters of the sections that the core has none for, once they are set. @type {Record<string, typeof KIND_FILTER>} */
    this.filters = {};
    this.expanded = new Set(); // projects, by id
    this.git = new Map(); // the checkouts of a project that was looked at, by its id
    this.limits = {};
    this.grouped = false; // by project
    this.dense = false;
    /** What Enter in the search does. @type {((cx?: any) => void) | null} */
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
    this.set(cx, { limits: {} });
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

  /** Opens the unified search modal and focuses its input. */
  openSearch(cx = null) {
    if (!this.searchModal.is_open()) this.searchModal.open();
    this.search.focus();
    cx?.notify();
  }

  /** Closes the unified search modal. */
  closeSearch(cx = null) {
    if (this.searchModal.is_open()) this.searchModal.dismiss();
    this.forgetSearch();
    this.searchOnly = NO_FILTER;
    this.searchScope = 0;
    this.limits = {};
    cx?.notify();
  }

  /** What was typed goes with the modal: the list behind it has no field that would say why it is short. */
  forgetSearch() {
    if (this.text === "") return;
    this.text = "";
    this.echoes.push("");
    this.search.set_value("");
    send({ type: "set_filter", text: "" });
  }

  /** Filter projects and sessions: opens the unified search modal and gives it focus. */
  filterAsked() {
    // not from within a selector
    Promise.resolve().then(() => {
      this.openSearch();
      send({ type: "set_focus", widget: "" });
    });
  }

  /** What the lists are made from, for one draw. */
  read() {
    const { machines = [], machines_enabled = false, items, docks, allowed = {}, host } = this.workspaces.value;
    const sessions = this.sessions.value;
    const known = [...[...this.git.values()].flat(), ...(this.checkouts.value ?? [])]; // the last of a path wins: the live one
    const linked = new Map((machines_enabled ? machines : []).map((one) => [one.no, one]));
    const there = (no) => !no || linked.get(no)?.status === "online";
    const online = (s) => there(s.machine);
    return {
      sessions,
      places: placesOf(items, docks),
      open: sessions.open ?? [],
      history: sessions.history ?? [],
      chats: sessions.chat_history ?? [],
      hidden: sessions.show_hidden === true,
      running: !!sessions.only_running,
      waiting: !!sessions.only_waiting,
      pinned: !!sessions.only_pinned,
      attention: sessions.view === "attention",
      query: this.search.value().trim(),
      enabled: machines_enabled,
      machines: linked,
      alone: linked.size === 0,
      grouped: this.grouped,
      host: host || "this Mac",
      branches: new Map(known.map((one) => [one.path, branchOf(one)])),
      may: (type) => allowed[type] !== false,
      online,
      waits: (s) => online(s) && isWaiting(s),
      reachable: (project) => !project.missing && there(project.machine),
    };
  }

  // ---- menus and dialogs ----

  openMenu(cx, entries) {
    this.entries = entries;
    this.menu.set_items(entries.map(({ item }) => item));
    this.menu.open();
    cx.notify();
  }

  choose(id, cx) {
    this.entries.find(({ item }) => item.id === id && !item.disabled)?.does(cx);
  }

  ask(cx, question) {
    this.prompt.open(cx, question);
  }

  showInfo(cx, file) {
    this.info.open(cx, file);
  }

  /** A row whose menu opens on a right click too, wherever it is pressed. */
  withMenu(row, entries) {
    return div().w_full().child(row).on_mouse_down("right", (_, cx) => this.openMenu(cx, entries()));
  }

  /** The `⋯` of a row. */
  more(key, title, entries) {
    return IconButton.new(`more-${key}`, "ellipsis", `Actions for ${title}`).size("sm").on_click(inner((cx) => this.openMenu(cx, entries())));
  }

  recentFolders() {
    return (this.workspaces.value.recent_folders ?? []).filter((folder) => folder.path);
  }

  addProject(cx) {
    this.ask(cx, newProject(this.recentFolders()));
  }

  openFolder(cx) {
    this.ask(cx, {
      title: "Open folder in the IDE", label: "Folder", submit: "Open", folder: true, help: "It is not added to your projects.",
      offers: this.recentFolders().filter((folder) => !folder.missing), make: (path) => ({ type: "open_workspace", path }),
    });
  }

  // ---- what is done ----

  /** From the projects back to the sessions. */
  back() {
    setUi({ sidebar_tab: null });
    // it was one of the core's own tabs that asked for the projects
    if (OF_PROJECTS.has(this.leftTab.value)) void send({ type: "set_left_tab", tab: "sessions", keep_layout: true });
  }

  openFirst() {
    if (this.searchModal.is_open() || this.text.trim()) {
      const go = this.first;
      if (go) {
        this.closeSearch();
        go();
      }
    }
  }

  /** The user opened it, so one whose agent has exited starts again. */
  focusSession(s) {
    const ui = store.getState().ui;
    const hadPending = ui.jobs_pending === true || ui.mods_pending === true;
    if (ui.jobs_open || ui.mods_open || ui.atlas_open || hadPending) {
      setUi({ jobs_open: false, mods_open: false, atlas_open: false, ...(ui.jobs_pending ? { jobs_pending: null } : {}), ...(ui.mods_pending ? { mods_pending: null } : {}) });
    }
    if (hadPending) void send({ type: "set_left_tab", tab: "sessions", keep_layout: true });
    // `reopen` is the window's own, and so not in the table that the types are made of (Focus_Session, commands.odin)
    send(/** @type {any} */ ({ type: "focus_session", session: s.id, reopen: true }));
  }

  /** Takes the filter of the sessions away. */
  showAll() {
    send({ type: "set_filter", running: false, waiting: false, pinned: false });
    if (this.sessions.value.view === "attention") send({ type: "set_sidebar_view", view: "projects" });
  }


  selectProject(cx, project) {
    send({ type: "select_project", project_id: project.id });
    this.look(cx, project);
  }

  expand(cx, project) {
    toggled(this.expanded, project.id);
    if (this.expanded.has(project.id)) this.look(cx, project);
    cx.notify();
  }

  /** Asks for a project's checkouts. */
  look(cx, project) {
    cx.spawn((cx) =>
      lookAt(cx, project, (worktrees) => {
        this.git.set(project.id, worktrees);
        cx.notify();
      }),
    );
  }

  /** The checkouts of a project: as they are now for the one on screen, else as they were last asked for. */
  checkoutsOf(project) {
    const live = this.checkouts.value ?? [];
    return live.some((one) => one.path === project.cwd) ? live : (this.git.get(project.id) ?? []);
  }

  // ---- parts of a list ----

  /** A heading that folds what is under it. */
  heading(key, title, n, ...actions) {
    const folded = this.folded.has(key);
    return Row.new()
      .spacing("xs")
      .inset("sm", "xs")
      .label(`${title}, ${n}`)
      .on_click((_, cx) => this.fold(cx, key))
      .child(Icon.new(folded ? "chevron-right" : "chevron-down").size("sm").ink("muted"))
      .child(Text.new(title).size("xs").weight("semibold").ink("muted"))
      .child(quiet(String(n)).flex_1())
      .children(actions);
  }

  fold(cx, key) {
    this.set(cx, { folded: toggled(this.folded, key) });
  }

  /** @returns {any[]} */
  paged(key, rows, draw) {
    // Expanding a group must not insert results above it and push it out of view.
    const limit = this.limits[key] ?? PAGE;
    const page = rows.slice(0, limit).map(draw);
    if (rows.length > limit) page.push(Button.new(`show-more-${key}`).label(`Show more (${rows.length - limit})`).size("sm").variant("ghost")
      .on_click((_, cx) => this.set(cx, { limits: { ...this.limits, [key]: limit + PAGE } })));
    return page;
  }

  empty(title, icon, text, action) {
    return Stack.new().h(200).flex_none().child(EmptyState.new(title).icon(icon).description(text).when(!!action, (empty) => empty.action(action)));
  }

  // ---- sessions ----

  /** `under`: what the section it is in says already. */
  sessionRow(at, s, under = []) {
    const { sessions, places, machines, branches, may } = at;
    const key = `session-${sessionKey(s)}`;
    const [host, place, title, online] = [machines.get(s.machine), places.get(s.project), titleOf(s), at.online(s)];
    const [icon, runs, ink] = harness(s);
    const current = s.id === sessions.current && !sessions.global_view;
    const [word, mark] = [statusOf(s, online)[1], markOf(s, online)];
    const branch = branches.get(s.cwd) ?? (s.cwd && s.cwd !== place?.project.cwd ? s.cwd.split("/").findLast(Boolean) : "");
    // a state that is no pill is here, but for that nothing goes on
    const state = !mark && !["Idle", "Done"].includes(word) && !(!online && under.includes(host?.name)) && word;
    const about = [host?.name, place?.name ?? "Chats", branch].filter((one) => one && !under.includes(one));
    const file = { project_id: s.project, pi_session_id: s.pi_session_id };
    const menu = () => sessionMenu(this, at, s);
    const buttons = [
      ...(s.pi_session_id && s.project && !s.machine && may("session_info")
        ? [IconButton.new(`info-${key}`, "info", `Session info of ${title}`).size("sm").on_click(inner((cx) => this.showInfo(cx, file)))]
        : []),
      this.more(key, title, menu),
    ];
    const first = Row.new()
      .spacing("xs")
      .when(isAsking(s, online), (line) => line.child(Icon.new("circle-alert").size("sm").ink("warning")))
      .child(Tooltip.new(title).flex_1().min_w_0().child(Text.new(title).weight(current ? "semibold" : s.unseen ? "medium" : "normal").ink(current ? "accent" : "primary")))
      .when(this.dense && !!mark, (line) => line.child(StatusPill.new(...mark)))
      .children(this.dense ? buttons : []);
    const second = Row.new()
      .spacing("xs")
      .when(!!mark, (line) => line.child(StatusPill.new(...mark)))
      .child(quiet([state, ...about, s.hidden && "Hidden"].filter(Boolean).join(" · ") || runs).flex_1().min_w_0())
      .when(s.comments > 0, (line) => line.child(Badge.new(count(s.comments, "comment")).tone("accent")))
      .when(!!s.pinned, (line) => line.child(Icon.new("star-fill").size("sm").ink("muted")))
      .children(buttons);
    const row = Row.new()
      .spacing("sm")
      .inset("sm", "xs")
      .label(`${title}, ${runs}, ${word}`)
      .selected(current)
      .on_click(() => this.focusSession(s))
      .child(Icon.new(icon).ink(online ? ink : "muted"))
      .child(Stack.new().flex_1().min_w_0().child(first).when(!this.dense, (lines) => lines.child(second)));
    return this.withMenu(row, menu);
  }

  savedRow(at, s) {
    const [key, place, title] = [`saved-${s.id}`, at.places.get(s.project_id), titleOf(s)];
    const [icon, runs] = harness(s);
    const menu = () => savedMenu(this, at, s);
    const row = Row.new()
      .spacing("sm")
      .inset("sm", "xs")
      .label(`Resume ${title}, ${runs}`)
      .disabled(!!s.gone)
      .on_click(() => this.resume(s))
      .child(Icon.new(icon).ink("muted"))
      .child(Text.new(title).ink("secondary").flex_1())
      .when(!!s.pinned, (line) => line.child(Icon.new("star-fill").size("sm").ink("muted")))
      .child(quiet(s.gone ? "Missing" : [place?.name, ago(s.updated_ts)].filter(Boolean).join(" · ")).max_w("45%").flex_none())
      .child(this.more(key, title, menu));
    return this.withMenu(row, menu);
  }

  resume(s) {
    send({ type: "open_session", project_id: s.project_id, pi_session_id: savedId(s) });
  }

  /** Rows under a heading. What waits for the user is never folded away. */
  section(at, /** @type {import("./model.js").Group} */ group, under = []) {
    const { key, title, rows, project } = group;
    const folded = this.folded.has(key);
    const menu = () => projectMenu(this, at, project, title);
    const heading = this.heading(key, title, rows.length, ...(project ? [this.more(`group-${key}`, title, menu)] : []));
    return Stack.new()
      .spacing("xxs")
      .child(project ? this.withMenu(heading, menu) : heading)
      .children(rows.filter((s) => !folded || at.waits(s)).map((s) => this.sessionRow(at, s, [...under, title])));
  }

  /** The saved sessions and the saved chats, for as far as the filters are about them. */
  saved(at) {
    // a saved session neither runs nor waits
    if (at.running || at.waiting || at.attention) return [];
    return [["saved", "Saved sessions", at.history], ["chats", "Saved chats", at.chats]]
      .map(([key, title, all]) => ({ key, title, rows: savedSessions(all, { ...at, sort: at.sessions.sort }) }))
      .filter(({ rows }) => rows.length > 0);
  }

  /** The filter in a section's heading: what it is set to, if to anything. */
  filterButton(key, title, set, entries) {
    const open = inner((cx) => this.openMenu(cx, entries()));
    const tip = `Filter and sort ${title.toLowerCase()}`;
    return set
      ? Button.new(`filter-${key}`).label(set).icon("list-filter").size("sm").variant("ghost").selected(true).tooltip(tip).on_click(open)
      : IconButton.new(`filter-${key}`, "list-filter", tip).size("sm").on_click(open);
  }

  /**
   * A section of a machine, while it has any: its heading, with a filter of its own, and what that leaves. The
   * filter of the sessions is the core's, and so the same on every machine. `clear`: takes its own away.
   * @returns {{ kind: string, title: string, filter: any, rows: any[], waiting: any[], clear: (cx: any) => void, draw: (under?: string[]) => any }[]}
   */
  kind(at, prefix, kind, title, open) {
    const key = prefix + kind;
    const core = kind === "sessions";
    const filter = core ? at : (this.filters[key] ?? KIND_FILTER);
    if (!open.some((s) => core || filter.hidden || !s.hidden || isUrgent(s, at.online(s)))) return [];
    const fit = shownSessions({ ...at, ...filter, open });
    const rows = core ? fit : ranked(fit, filter.sort).filter((s) => !filter.attention || needsUser(s, at.online(s)));
    const waiting = rows.filter(at.waits);
    const change = (cx, more) => this.set(cx, { filters: { ...this.filters, [key]: { ...(this.filters[key] ?? KIND_FILTER), ...more } } });
    const entries = () => (core ? sessionsFilter(this, this.read()) : kindFilter(title, this.filters[key] ?? KIND_FILTER, change));
    const draw = (under = []) => {
      const list = Stack.new().spacing("xxs").child(this.heading(key, title, rows.length, this.filterButton(key, title, filterLabel(filter), entries)));
      const inside = this.folded.has(key)
        ? waiting.map((s) => this.sessionRow(at, s, under))
        : rows.length === 0
          ? [core && at.alone ? this.noSessions(at, true) : Row.new().inset("sm", "xs").child(quiet(isNarrowed(filter) ? `No ${title.toLowerCase()} fit this filter` : "All of them are hidden"))]
          : core
            ? this.groups(at, groupsOf(rows, { ...at, sort: at.sessions.sort ?? "recent", prefix }), under)
            : [...rows.filter((s) => s.pinned), ...rows.filter((s) => !s.pinned)].map((s) => this.sessionRow(at, s, [...under, title]));
      const all = !at.alone && inside.length > 0 ? list.child(nest(...inside)) : list.children(inside);
      return kind === "docks" ? Area.new("dock").child(all) : all;
    };
    return [{ kind, title, filter, rows, waiting, clear: (cx) => change(cx, NO_FILTER), draw }];
  }

  /** With no other group beside it, "Sessions" says what "Active" would. */
  groups(at, groups, under) {
    const [only] = groups;
    return groups.length === 1 && only.key.endsWith("active") ? only.rows.map((s) => this.sessionRow(at, s, under)) : groups.map((group) => this.section(at, group, under));
  }

  /** Machine, kind, session. With this Mac alone there is nothing to tell apart: its kinds are the top level. */
  sessionList(at) {
    const tree = machineTree(at).map((one) => ({ ...one, parts: KINDS.flatMap(([kind, title]) => this.kind(at, one.prefix, kind, title, one.kinds[kind])) }));
    // of a filter only what it leaves: a machine without any says nothing of it
    const shown = isNarrowed(at) ? tree.filter(({ parts }) => parts.some(({ rows }) => rows.length > 0)) : tree;
    const rows = at.alone ? tree[0].parts.map(({ draw }) => draw()) : shown.map((one) => this.machine(at, one));
    const lost = this.lostFilters(at, tree, at.alone ? tree : shown.filter(({ machine }) => !this.folded.has(`machine-${machine.no}`)));
    const clear = (cx) => lost.forEach((one) => one.clear(cx));
    const some = tree.some(({ kinds }) => kinds.sessions.length > 0);
    return Stack.new()
      .flex_1()
      .min_h_0()
      .child(ScrollArea.new("sessions").child(Stack.new().spacing("xs").inset("xs").children(rows.length > 0 ? rows : [this.noSessions(at, some, clear)])))
      .when(rows.length > 0 && lost.length > 0, (part) =>
        part.child(
          Stack.new()
            .flex_none()
            .inset("xs", "none")
            .child(
              Row.new()
                .spacing("sm")
                .inset("sm", "xs")
                .child(Icon.new("list-filter").ink("accent"))
                .child(quiet(lost.map(({ says }) => says).join(" · ")).flex_1().min_w_0())
                .child(Button.new("filters-clear").label("Clear").size("sm").variant("ghost").tooltip("Show what this filter leaves out").on_click((_, cx) => clear(cx))),
            ),
        ),
      );
  }

  /**
   * The filters that are on while their buttons are out of sight: `open` are the machines whose sections are drawn.
   * @returns {{ says: string, clear: (cx: any) => void }[]}
   */
  lostFilters(at, tree, open) {
    const drawn = new Set(open.flatMap(({ parts }) => parts));
    const lost = tree.flatMap(({ machine, parts }) =>
      parts
        .filter((part) => part.kind !== "sessions" && isNarrowed(part.filter) && !drawn.has(part))
        .map(({ title, filter, clear }) => ({ says: `${title} on ${machine.name}: ${filterLabel({ ...filter, hidden: false })}`, clear })),
    );
    // that of the sessions is one for all: any of its buttons will do
    if (!isNarrowed(at) || [...drawn].some(({ kind }) => kind === "sessions")) return lost;
    return [{ says: `Sessions: ${filterLabel({ ...at, hidden: false })}`, clear: () => this.showAll() }, ...lost];
  }

  /** Why there is nothing, and what gets the user on. `some`: there are sessions that are not shown. */
  noSessions(at, some, clearing = (/** @type {any} */ _) => this.showAll()) {
    const start = Button.new("empty-new").label("New session").icon("plus").variant("primary").on_click(() => setUi({ new_menu_open: true }));
    const clear = Button.new("empty-clear").label("Clear filters").on_click((_, cx) => clearing(cx));
    const show = Button.new("empty-hidden").label("Show hidden").on_click(() => void send({ type: "set_filter", show_hidden: true }));
    if (at.sessions.open === undefined) return this.empty("Waiting for Deckhand", "circle-alert", this.core.value || "The sessions come with its background core.", null);
    if (isNarrowed(at)) return this.empty("No matching sessions", "search", "No open session fits this filter.", clear);
    if (some && !at.hidden) return this.empty("Every session is hidden", "eye-off", "They run on. Show them to get back to them.", show);
    // The Deck beside this list already explains how to start. Leave room for the Bridge destinations.
    return Stack.new().h(80).flex_none().child(EmptyState.new("No open sessions").action(start.size("sm")));
  }

  // ---- machines ----

  /** A machine: how it is, what gets it on, and what is open there. Folded, what waits for the user stays. */
  machine(at, { machine, parts }) {
    const { no, name, status } = machine;
    const key = `machine-${no}`;
    const [folded, online, request, label] = [this.folded.has(key), status === "online", machineCommand(machine), machine.label || status];
    const n = parts.reduce((sum, { rows }) => sum + rows.length, 0);
    const why = (this.linked.value ?? []).find((one) => one.no === no)?.why;
    const tone = machineTone(machine);
    const ink = online || tone === "neutral" ? "muted" : tone;
    // in a narrow column the name has the room: the icon and the line below still say how it is
    const state = Row.new().flex_1().min_w_0().justify("end").child(quiet(label).ink(ink).min_w_0());
    const menu = () => machineMenu(this, at, machine);
    const line = Row.new()
      .spacing("xs")
      .inset("sm", "xs")
      .label(`${name}, ${label}, ${n}`)
      .on_click((_, cx) => this.fold(cx, key))
      .child(Icon.new(folded ? "chevron-right" : "chevron-down").size("sm").ink("muted"))
      .child(Icon.new(no > 0 ? "server" : "laptop").size("sm").ink(online ? "success" : ink))
      .child(Text.new(name).size("sm").weight("semibold").min_w_0())
      .when(n > 0, (row) => row.child(quiet(String(n)).flex_none()))
      .child(no > 0 && !online ? Tooltip.new([label, why].filter(Boolean).join(": ")).child(state).flex_1().min_w_0() : state)
      .when(!!request, (row) => row.child(IconButton.new(`act-${key}`, machineIcon(machine), `${name}: ${machine.action}`).size("sm").disabled(!at.may(request.type)).on_click(inner(() => void send(request)))))
      .when(no > 0, (row) => row.child(this.more(key, name, menu)));
    const inside = folded ? parts.flatMap(({ waiting }) => waiting.map((s) => this.sessionRow(at, s, [name]))) : [...this.machineNote(at, machine, why, parts.length > 0), ...parts.map(({ draw }) => draw([name]))];
    return Stack.new().spacing("xxs").child(no > 0 ? this.withMenu(line, menu) : line).when(inside.length > 0, (part) => part.child(nest(...inside)));
  }

  /** What there is to say of a machine, and that nothing is open there: a line each. */
  machineNote(at, machine, why, some) {
    const { no, name, status } = machine;
    const bad = ["warning", "danger"].includes(machineTone(machine));
    const said = why ? [Row.new().inset("sm", "xs").child(Text.new(why).size("xs").ink(bad ? "warning" : "muted").wrap().flex_1().min_w_0())] : [];
    // why it is not there says that nothing is open too
    if (some || (why && status !== "online")) return said;
    // one without a project has nothing to start a session in
    const bare = status === "online" && machine.hub_add_project && ![...at.places.values()].some(({ project, chats }) => !chats && project.machine === no);
    return [
      ...said,
      Row.new()
        .spacing("xs")
        .inset("sm", "xs")
        .child(quiet(status === "online" ? "Nothing open" : "Not connected yet").flex_1())
        .when(!!bare, (row) => row.child(IconButton.new(`folder-machine-${no}`, "plus", `Add folder on ${name}…`).size("sm").disabled(!at.may("add_project")).on_click((_, cx) => this.ask(cx, newFolder(machine))))),
    ];
  }

  // ---- projects ----

  /** `alone`: without what is under it, as a search has it. */
  projectRow(at, row, alone = false) {
    const { project, dock, name, sessions, needs } = row;
    const key = `project-${project.id}`;
    const [checkouts, open, selected] = [this.checkoutsOf(project), !alone && this.expanded.has(project.id), project.id === this.workspaces.value.selected];
    const menu = () => projectMenu(this, at, project, name);
    const own = checkouts.find((one) => one.path === project.cwd);
    const about = own ? [branchOf(own), ...gitNotes(own)] : [project.cwd ?? project.label];
    const first = Row.new()
      .spacing("xs")
      .child(Text.new(name).weight(selected ? "medium" : "normal").flex_1())
      .when(!!project.missing, (line) => line.child(StatusPill.new("danger", "Missing")))
      .when(needs > 0, (line) => line.child(Badge.new(`${needs} waiting`).tone("warning")))
      .when(sessions.length > 0, (line) => line.child(Badge.new(String(sessions.length)).tone(selected ? "accent" : "neutral")));
    const second = Row.new()
      .spacing("xxs")
      .when(!!own, (line) => line.child(Icon.new("worktree").size("sm").ink("muted")))
      .child(quiet([at.machines.get(project.machine)?.name, ...about].filter(Boolean).join(" · ")).ink(own?.dirty > 0 ? "warning" : "muted").flex_1())
      .when(!!project.pinned, (line) => line.child(Icon.new("star-fill").size("sm").ink("muted")))
      .when(!!dock, (line) => line.child(IconButton.new(`dock-${key}`, "dry-dock", "Open the Dry Docks").size("sm").on_click(inner(() => setUi({ dry_dock_open: true })))))
      .child(IconButton.new(`new-${key}`, "plus", `New session in ${name}`).size("sm").disabled(!at.reachable(project)).on_click(inner(() => void startIn(project))))
      .child(this.more(key, name, menu));
    const shown = Row.new()
      .spacing("xs")
      .inset("xs", "xs")
      .label(name)
      .selected(selected)
      .on_click((_, cx) => this.selectProject(cx, project))
      .when(!alone, (line) => line.child(IconButton.new(`expand-${key}`, open ? "chevron-down" : "chevron-right", open ? "Fold" : "Show sessions and checkouts").size("sm").on_click(inner((cx) => this.expand(cx, project)))))
      .child(dock ? dockIcon() : Icon.new("folder").ink(selected ? "accent" : "secondary"))
      .child(Stack.new().flex_1().min_w_0().child(first).child(second));
    const line = this.withMenu(shown, menu);
    if (!open) return line;
    const saved = savedSessions(at.history.filter((s) => s.project_id === project.id), { places: at.places, query: "", pinned: false, hidden: at.hidden }).slice(0, FEW);
    const under = [
      ...checkouts.filter((one) => one !== own).map((one) => this.checkoutRow(project, one)),
      ...sessions.map((s) => this.sessionRow(at, s, [name])),
      ...saved.map((s) => this.savedRow(at, s)),
    ];
    return Stack.new()
      .child(line)
      .child(Stack.new().pl(20).children(under.length > 0 ? under : [Row.new().inset("sm", "xs").child(quiet("No sessions or other checkouts"))]));
  }

  /** Another checkout of a project's repository. */
  checkoutRow(project, checkout) {
    const { path } = checkout;
    const branch = branchOf(checkout);
    const usable = !checkout.missing && !checkout.bare;
    const notes = [checkout.missing && "missing", checkout.locked && "locked", checkout.merged && "merged", checkout.cleanup, ...gitNotes(checkout)].filter(Boolean).join(" · ");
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
      .on_click(() => browse(path, project.cwd))
      .child(Icon.new("worktree").ink("muted"))
      .child(Text.new(branch).size("sm").mono().flex_1())
      .when(notes !== "", (row) => row.child(quiet(notes).ink(checkout.cleanup_error ? "danger" : checkout.dirty > 0 ? "warning" : "muted").flex_none()))
      .when(!!checkout.cleanable, (row) => row.child(IconButton.new(`clean-${project.id}-${path}`, "delete", "Remove the merged worktree and its branch").size("sm").on_click(inner(cleanUp))))
      .when(usable, (row) => row.child(IconButton.new(`work-${project.id}-${path}`, "plus", "New pi session here").size("sm").on_click(inner(() => void send({ type: "worktree_session", project_id: project.id, path })))));
  }

  /** The folders that were opened in the IDE, and are no projects. @returns {any[]} */
  folders(at) {
    const folders = this.recentFolders();
    if (folders.length === 0) return [];
    const rows = folders.map((folder) => {
      const { id, label, path, missing } = folder;
      const menu = () => folderMenu(this, at, folder);
      const row = Row.new()
        .spacing("sm")
        .inset("sm", "xs")
        .label(`Open ${label} in the IDE`)
        .disabled(!!missing)
        .on_click(() => void send({ type: "open_workspace", path }))
        .child(Icon.new("folder-open").ink("muted"))
        .child(Text.new(label).flex_none())
        .child(quiet(missing ? "Missing" : path).flex_1())
        .child(this.more(`folder-${id}`, label, menu));
      return this.withMenu(row, menu);
    });
    return [Stack.new().spacing("xxs").child(this.heading("folders", "Folders", folders.length)).children(this.folded.has("folders") ? [] : rows)];
  }

  projectList(at) {
    const { sort, can_forget_missing, items } = this.workspaces.value;
    const rows = projectRows({ ...at, machine: "all", sort });
    const add = (id) => Button.new(id).label("Add project").icon("plus").disabled(!at.may("add_project")).on_click((_, cx) => this.addProject(cx));
    const list = Stack.new().spacing("xxs").inset("xs");
    if (rows.length === 0) list.child(this.empty("No projects", "folder", items ? "Add a folder to start agents in it." : this.core.value || "They come with Deckhand's background core.", items && add("empty-add").variant("primary")));
    list
      .children(this.paged("projects", rows, (row) => this.projectRow(at, row)))
      .children(this.folders(at));
    return Stack.new()
      .flex_1()
      .min_h_0()
      .child(
        Row.new()
          .flex_none()
          .spacing("xxs")
          .inset("sm", "none")
          .child(Button.new("back").label("Sessions").icon("chevron-left").size("sm").variant("ghost").on_click(() => this.back()))
          .child(quiet(count(rows.length, "project")).flex_1())
          .child(this.filterButton("projects", "Projects", at.hidden ? "Hidden too" : "", () => projectsFilter(this.read(), this.workspaces.value.sort ?? "recent")))
          .child(IconButton.new("rescan", "refresh-cw", "Look for projects again").size("sm").on_click(() => void send({ type: "rescan" })))
          .child(add("add-project").size("sm")),
      )
      .when(!!can_forget_missing, (part) =>
        part.child(
          Row.new()
            .flex_none()
            .spacing("xs")
            .inset("sm", "xs")
            .child(Icon.new("triangle-alert").size("sm").ink("warning"))
            .child(Text.new("Some projects' folders are gone").size("sm").ink("secondary").flex_1())
            .child(Button.new("forget-missing").label("Forget missing").size("sm").on_click(() => void send({ type: "projects_forget_missing" }))),
        ),
      )
      .child(ScrollArea.new("projects").child(list));
  }

  // ---- the frame ----

  /** One unified IDE-style search & filter modal across open sessions, projects, saved sessions and chats. */
  searchDialog(all) {
    if (!this.searchModal.is_open()) return FormModal.new(this.searchModal, "Search").frameless();
    const at = { ...all, ...this.searchOnly };
    const scope = this.searchScope;
    const { sessions, query, attention, running, waiting, pinned, hidden } = at;
    const active = isNarrowed(at) || hidden || query !== "" || scope !== 0;
    const want = (i) => scope === 0 || scope === i;
    const open = want(1) ? ranked(shownSessions(at), sessions.sort ?? "recent").filter((s) => !attention || needsUser(s, at.online(s))) : [];
    const projects = want(2) && !running && !waiting && !attention ? projectRows({ ...at, machine: "all", sort: this.workspaces.value.sort }).filter(({ project }) => !pinned || project.pinned) : [];
    const saved = want(3) || want(4)
      ? this.saved(at).filter(({ key }) => (key === "saved" && want(3)) || (key === "chats" && want(4)))
      : [];
    const resumable = saved.flatMap(({ rows }) => rows).find((s) => !s.gone);
    this.first = open[0]
      ? () => this.focusSession(open[0])
      : projects[0]
        ? () => void send({ type: "select_project", project_id: projects[0].project.id })
        : resumable ? () => this.resume(resumable) : null;

    const chip = ([id, label]) =>
      Button.new(`search-filter-${id}`).label(label).size("sm").variant(at[id] ? "secondary" : "ghost").selected(at[id]).on_click((_, cx) => this.set(cx, { searchOnly: { ...this.searchOnly, [id]: !at[id] }, limits: {} }));
    const goAndClose = (fn) => () => {
      this.closeSearch();
      fn();
    };

    const list = Stack.new().spacing("xs").inset("sm");
    if (open.length > 0) {
      list.child(
        Stack.new()
          .spacing("xxs")
          .child(Row.new().spacing("xs").inset("sm", "xs").child(Text.new("Open sessions").size("xs").weight("semibold").ink("muted")).child(quiet(String(open.length))))
          .children(this.paged("search-open", open, (s) => this.searchOpenRow(at, s, goAndClose))),
      );
    }
    if (projects.length > 0) {
      list.child(
        Stack.new()
          .spacing("xxs")
          .child(Row.new().spacing("xs").inset("sm", "xs").child(Text.new("Projects").size("xs").weight("semibold").ink("muted")).child(quiet(String(projects.length))))
          .children(this.paged("search-projects", projects, (row) => this.searchProjectRow(at, row, goAndClose))),
      );
    }
    for (const { key, title, rows } of saved) {
      list.child(
        Stack.new()
          .spacing("xxs")
          .child(Row.new().spacing("xs").inset("sm", "xs").child(Text.new(title).size("xs").weight("semibold").ink("muted")).child(quiet(String(rows.length))))
          .children(this.paged(`search-${key}`, rows, (s) => this.searchSavedRow(at, key, s, goAndClose))),
      );
    }
    if (open.length + projects.length + saved.length === 0) {
      list.child(
        this.empty(
          query ? `Nothing matches “${query}”` : "Nothing matches these filters",
          "search",
          "Try another word, switch scope, or clear the active filters.",
          active ? Button.new("search-empty-clear").label("Clear filters").on_click((_, cx) => this.clearSearch(cx)) : null,
        ),
      );
    }

    return FormModal.new(this.searchModal, "Search")
      .frameless()
      .width(680)
      .height(560)
      .on_close((_, cx) => this.closeSearch(cx))
      .child(
        Stack.new()
          .size_full()
          .child(
            Stack.new()
              .flex_none()
              .spacing("sm")
              .inset("md")
              .child(
                Row.new()
                  .spacing("xs")
                  .child(Stack.new().flex_1().min_w_0().child(SearchInput.new(this.search).label("Search sessions, projects and chats")))
                  .child(Button.new("search-commands").label("Commands").icon("terminal").size("sm").variant("ghost").tooltip("Command Palette, ⌘K").on_click(goAndClose(() => run("palette"))))
                  .child(Button.new("search-files").label("In files").icon("file-text").size("sm").variant("ghost").tooltip("Search in project files, ⇧⌘F").on_click(goAndClose(() => run("search_project"))))
                  .child(IconButton.new("search-close", "close", "Close").variant("ghost").on_click((_, cx) => this.closeSearch(cx))),
              )
              .child(
                Row.new()
                  .spacing("sm")
                  .flex_wrap()
                  .child(SegmentedControl.new("search-scope", SEARCH_SCOPES).index(scope).on_select((index, cx) => this.set(cx, { searchScope: index, limits: {} })))
                  .children([...FILTERS.map(chip), chip(["hidden", "Hidden"])])
                  .when(active, (row) => row.child(Button.new("search-clear").label("Clear").size("sm").variant("ghost").on_click((_, cx) => this.clearSearch(cx)))),
              ),
          )
          .child(Divider.new())
          .child(ScrollArea.new("search-results").flex_1().min_h_0().child(list)),
      );
  }

  clearSearch(cx) {
    this.forgetSearch();
    this.set(cx, { searchScope: 0, searchOnly: NO_FILTER, limits: {} });
  }

  searchOpenRow(at, s, goAndClose) {
    const [icon, runs, ink] = harness(s);
    const place = at.places.get(s.project);
    const host = at.machines.get(s.machine);
    const mark = markOf(s, at.online(s));
    const about = [host?.name, place?.name ?? "Chats"].filter(Boolean).join(" · ");
    return Row.new()
      .spacing("sm")
      .inset("sm", "xs")
      .label(`${titleOf(s)}, ${runs}`)
      .selected(s.id === at.sessions.current && !at.sessions.global_view)
      .on_click(goAndClose(() => this.focusSession(s)))
      .child(Icon.new(icon).size("sm").ink(ink))
      .child(Stack.new().flex_1().min_w_0().child(Text.new(titleOf(s)).size("sm").weight("medium")).when(about !== "", (el) => el.child(quiet(about))))
      .when(Boolean(mark), (row) => row.child(StatusPill.new(/** @type {any} */ (mark)[0], /** @type {any} */ (mark)[1])))
      .when(s.pinned === true, (row) => row.child(Icon.new("star-fill").size("sm").ink("muted")));
  }

  searchProjectRow(at, { project, name, sessions }, goAndClose) {
    const host = at.machines.get(project.machine);
    const about = [host?.name, project.cwd, sessions.length > 0 && `${sessions.length} open`].filter(Boolean).join(" · ");
    return Row.new()
      .spacing("sm")
      .inset("sm", "xs")
      .label(name)
      .on_click(goAndClose(() => void send({ type: "select_project", project_id: project.id })))
      .child(Icon.new(project.missing ? "circle-alert" : "folder").size("sm").ink(project.missing ? "warning" : "accent"))
      .child(Stack.new().flex_1().min_w_0().child(Text.new(name).size("sm").weight("medium")).when(about !== "", (el) => el.child(quiet(about))))
      .when(project.pinned === true, (row) => row.child(Icon.new("star-fill").size("sm").ink("muted")));
  }

  searchSavedRow(at, key, s, goAndClose) {
    const [icon, runs, ink] = harness(s);
    const place = at.places.get(s.project_id);
    const about = [key === "chats" ? "Chat" : place?.name, ago(s.updated_ts)].filter(Boolean).join(" · ");
    return Row.new()
      .spacing("sm")
      .inset("sm", "xs")
      .label(`${titleOf(s)}, ${runs}`)
      .disabled(s.gone === true)
      .on_click(goAndClose(() => this.resume(s)))
      .child(Icon.new(icon).size("sm").ink(ink))
      .child(Stack.new().flex_1().min_w_0().child(Text.new(titleOf(s)).size("sm")).when(about !== "", (el) => el.child(quiet(about))))
      .when(s.pinned === true, (row) => row.child(Icon.new("star-fill").size("sm").ink("muted")));
  }

  header(at, colors) {
    const { inbox, unread, approvals } = this.numbers.value;
    const agent = at.sessions.agent_name || "Atlas";
    const lights = this.lights.value;
    const mark = BrandMark.new().size("md");
    const name = Text.new("Deckhand").weight("semibold").flex_1();
    const actions = Row.new()
      .spacing("xs")
      .flex_none()
      .child(IconButton.new("search-open", "search", "Search sessions, projects and chats").on_click((_, cx) => this.openSearch(cx)))
      .child(IconButton.new("bell", "bell", bellTip(this.numbers.value)).on_click(() => run("notifications")))
      .when(unread + approvals > 0, (row) => row.child(Badge.new(short(unread + approvals)).tone(approvals > 0 ? "warning" : "accent")))
      .child(IconButton.new("hide-bridge", "panel-left", "Hide Bridge").on_click(() => run("toggle_left")));
    // The host handles presses on the fixed logo area. Keep actions outside it.
    // Measure the space left by the actions: a drag, a squeezed column or a badge can all change it.
    const brand = lights
      ? div().id("bridge-title").flex_1().min_w(lights + 24)
          .on_size_change(({ width }, cx) => {
            const fits = width >= lights + 108;
            if (fits === this.withName) return;
            this.withName = fits;
            cx.notify();
          })
          .child(Row.new().spacing("xs").child(Stack.new().w(lights - 8).flex_none()).child(mark).when(this.withName, (row) => row.child(name)))
      : Row.new().spacing("xs").flex_1().child(mark).child(this.compact.value ? Stack.new().flex_1() : name);
    return Stack.new()
      .flex_none()
      .spacing("sm")
      .inset("sm")
      .bg(Background.linear_gradient(118, colors.primary, colors.surface).opacity(0.13))
      .child(Row.new().spacing("xs").when(!!lights, (row) => row.flex_wrap()).child(brand).child(actions))
      .child(
        Row.new()
          .spacing("xs")
          .child(Button.new("new").label("New…").icon("plus").variant("primary").flex_1().on_click((_, cx) => this.openMenu(cx, newMenu(this, at))))
          .when(!this.noPi.value, (row) =>
            row.child(
              Area.new("atlas").flex_1().min_w_0().child(
                Row.new()
                  .spacing("xs")
                  .child(Button.new("atlas").label(agent).icon("bot").variant("subtle").selected(this.homeOpen.value).flex_1().on_click(() => run("toggle_agent")))
                  .when(inbox > 0, (row) => row.child(Row.new().flex_none().label(`${agent}: ${inbox} for you`).on_click(() => run("atlas_tab_inbox")).child(Badge.new(short(inbox)).tone("accent")))),
              ),
            ),
          ),
      );
  }

  /**
   * What else there is, each with its number, and a mark when something there needs the user. The first of
   * them, and Usage, open over the window; the pages open beside this column. The sessions stay listed.
   */
  nav(at, colors) {
    const { jobs, jobsUnread, mods, modsNeed, running, failed } = this.numbers.value;
    const left = this.leftTab.value;
    const page = (tab) => () => {
      if (tab === "all_jobs") setUi({ jobs_open: true, jobs_pending: true, mods_open: false, atlas_open: false });
      else if (tab === "mods") setUi({ mods_open: true, mods_pending: true, jobs_open: false, atlas_open: false });
      else if (tab === "services") setUi({ jobs_open: false, mods_open: false, atlas_open: false });
      void send({ type: "set_left_tab", tab, keep_layout: true });
    };
    const docks = (this.workspaces.value.docks ?? []).length;
    const projects = projectCount(at.places, at.hidden);
    const machines = at.machines.size;
    const chats = at.chats.length + at.open.filter((s) => !s.home && !s.machine && at.places.get(s.project)?.chats).length;
    /** @typedef {Parameters<ReturnType<typeof Icon.new>["ink"]>[0]} Ink */
    /** @type {(icon: string, ink: Ink, label: string, n: number, go: (cx: any) => void, more?: { on?: boolean, mark?: false | [Ink, string], fresh?: boolean, end?: any[] }) => any} */
    const item = (icon, ink, label, n, go, { on = false, mark = false, fresh = false, end = [] } = {}) =>
      Row.new()
        .flex_none()
        .spacing("sm")
        .inset("sm", "xs")
        .label([label, n > 0 && n, mark && mark[1]].filter(Boolean).join(", "))
        .selected(on)
        .on_click((_, cx) => go(cx))
        .child(Icon.new(icon).ink(ink))
        .child(Text.new(label).size("sm").weight(on ? "semibold" : "normal").min_w_0().when(!end.length, (text) => text.flex_1()))
        .when(!!mark, (row) => row.child(Icon.new("circle-alert").size("sm").ink(/** @type {any} */ (mark)[0])))
        .when(n > 0, (row) => row.child(fresh ? Badge.new(short(n)).tone("accent") : quiet(short(n)).mono()))
        .children(end);
    return Stack.new()
      .flex_none()
      .inset("xs")
      .bg(Background.linear_gradient(80, colors.primary, colors.surface).opacity(0.055))
      .child(Area.new("dock").child(item("dry-dock", "accent", "Dry Docks", docks, () => setUi({ dry_dock_open: true }))))
      .child(item("folder", "accent", "Projects", projects, () => run("show_projects")))
      .child(item("inbox", "link", "Chats", chats, () => run("show_chats")))
      .child(item("server", "info", "Machines", machines, () => setUi({ machines_open: true })))
      .child(item("folder-open", "link", "Open in IDE", 0, (cx) => this.openFolder(cx)))
      .child(item("calendar", "warning", "All jobs", jobs, page("all_jobs"), { on: left === "all_jobs", fresh: jobsUnread > 0 }))
      .child(item("palette", "info", "Mods", mods, page("mods"), { on: left === "mods", mark: modsNeed > 0 && ["warning", modsNeed === 1 ? "1 needs you" : `${modsNeed} need you`] }))
      .child(item("network", "success", "Services", running, page("services"), { on: left === "services", mark: failed > 0 && ["danger", `${failed} failed`] }))
      .child(item("chart-pie", "accent", "Usage", 0, () => run("usage_page")))
      .child(Divider.new())
      .child(item("settings", "muted", "Global settings", 0, () => run("settings"), { end: [quiet("⌘,")] }));
  }

  /** The column while it is shut. */
  rail(at) {
    const { needing, inbox, unread, approvals } = this.numbers.value;
    const agent = at.sessions.agent_name || "Atlas";
    /** @type {(icon: string, label: string, go: (cx: any) => void, ink?: any, on?: boolean) => any} */
    const item = (icon, label, go, ink = "secondary", on = false) =>
      Tooltip.new(label).child(Row.new().justify("center").inset("sm").label(label).selected(on).on_click((_, cx) => go(cx)).child(Icon.new(icon).ink(ink)));
    return Stack.new()
      .flex_1()
      .spacing("xs")
      .inset("xs", "sm")
      .when(!!this.lights.value, (rail) => rail.child(
        Stack.new().flex_none().child(Stack.new().h(36)).child(Row.new().justify("center").child(BrandMark.new().size("md"))),
      ))
      .child(item("panel-left", "Show Bridge, ⌘B", () => run("toggle_left")))
      .child(Divider.new())
      .child(item("plus", "New…", (cx) => this.openMenu(cx, newMenu(this, at)), "accent"))
      .when(!this.noPi.value, (el) => el.child(Area.new("atlas").child(item("bot", inbox > 0 ? `${agent}, ${inbox} for you` : agent, () => run("toggle_agent"), "accent", this.homeOpen.value))))
      .child(item("search", "Search sessions, projects and chats", (cx) => this.openSearch(cx)))
      .child(item("folder", "Projects", () => run("show_projects"), "accent"))
      .child(item("layout-dashboard", needing > 0 ? `Fleet, ${needYou(needing)}` : "Fleet", () => setUi({ fleet_open: true }), needing > 0 ? "warning" : "secondary"))
      .child(Stack.new().flex_1())
      .child(item("bell", bellTip(this.numbers.value), () => run("notifications"), approvals > 0 ? "warning" : unread > 0 ? "accent" : "secondary"))
      .child(item("settings", "Global settings, ⌘,", () => run("settings")))
      .child(Stack.new().flex_none().inset("sm")); // keep the last action above the host's override label
  }

  bridge(at, colors) {
    const tab = this.tab.value === "projects" ? "projects" : "sessions";
    return [this.header(at, colors), tab === "projects" ? this.projectList(at) : this.sessionList(at), Divider.new(), this.nav(at, colors)];
  }

  /** Folders of the Finder become projects. Files alone open, as they do anywhere else. */
  async dropped(folders, files) {
    for (const cwd of folders) await send({ type: "add_project", cwd });
    if (folders.length === 0) for (const path of files) await send({ type: "open_workspace", path });
  }

  render(cx) {
    const found = this.read();
    const at = { ...found, query: "" }; // what is typed is for the search alone
    this.first = null;
    return Panel.new()
      .w_full()
      .h_full()
      .child(
        DropArea.new("sidebar-drop")
          .on_outside((folders, files) => void this.dropped(folders, files))
          .child(Stack.new().size_full().spacing("none").children(this.open.value ? this.bridge(at, cx.theme().colors) : [this.rail(at)])),
      )
      .child(this.searchDialog(found))
      .child(CommandPalette.new(this.menu).on_run((id, cx) => this.choose(id, cx)))
      .child(this.prompt.draw())
      .child(this.info.draw(at.sessions.agent_name || "Atlas"));
  }
}
