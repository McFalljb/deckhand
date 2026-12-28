// The left column. Open it is the Bridge: the way to something new, the sessions or the projects under one
// filter, and the other pages below them. Shut it is a rail of icons. The lists are made in model.js, what
// the menus offer in menus.js, and the dialogs are in dialogs.js.

import { View, div } from "gpui-kit";
import { Area, Badge, BrandMark, Button, CommandPalette, ConfirmModal, Divider, DropArea, EmptyState, FormModal, Icon, IconButton, InputState, OverlayState, PaletteState, Panel, Row, ScrollArea, SearchInput, SegmentedControl, Stack, StatusPill, Text, Tooltip } from "deckhand-ui";
import { run, setUi, store, watch } from "deckhand";
import { shallow } from "../../lib/store.js";
import { browse, canSend, count, current, follow, inner, lookAt, send, short } from "./act.js";
import { Info, Prompt } from "./dialogs.js";
import { sidebarGround } from "./ground.js";
import { bellTip } from "./title.js";
import { agentIn, harnessName, iconOf, isAtlas, machineOf, runsIn, shows } from "../modals/parts.js";
import { repair } from "../overlays/machines.js";
import { went } from "../overlays/model.js";
import { isCandidate } from "../plugins/model.js";
import { folderMenu, kindFilter, machineMenu, newFolder, newMenu, newProject, projectMenu, projectsFilter, savedMenu, sessionMenu, sessionsFilter, startIn } from "./menus.js";
import {
  FILTERS, KINDS, NO_FILTER, ago, branchOf, filterLabel, gitNotes, groupsOf, harness, isAsking, isNarrowed, isUrgent, isWaiting, machineAction, pinned, machineTone, machineTree, markOf, needsUser,
  placesOf, projectCount, projectRows, ranked, savedSessions, shownSessions, statusOf, titleOf,
} from "./model.js";

/** The core's tabs that are about a project: the projects are what goes with them. */
const OF_PROJECTS = new Set(["docks", "tools", "inventory", "project_settings"]);
/** How many projects or saved sessions are drawn at first, and with each "Show more". */
const PAGE = 30;
/** How many saved sessions are under an open project. */
const FEW = 5;

const read = shows("sessions", "tabs", "agents", "history", "desk", "navigation", "workspaces", "projects", "start", "tools", "atlas", "actions", "file_tree");

/** @param {import("../../lib/store.js").DeckhandState} state */
function numbersOf({ views: { attention, notifications, jobs, plugins, atlas, services } }) {
  const mods = Object.values(plugins ?? {}).map(({ about }) => about).filter((mod) => !mod.archived);
  const having = (status) => Object.values(services ?? {}).filter((one) => one.status === status).length;
  return {
    needing: attention?.rows.filter((row) => needsUser(row)).length ?? 0,
    inbox: attention?.proposals ?? atlas?.proposals.length ?? 0,
    unread: notifications?.unread ?? 0,
    approvals: attention?.mail ?? 0,
    jobs: jobs?.jobs.length ?? 0,
    jobsUnread: jobs?.unread ?? 0,
    mods: mods.length,
    modsNeed: mods.filter((mod) => isCandidate(mod) || ["changed", "quarantined", "broken"].includes(mod.state)).length,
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
    this.state = watch(read, shallow);
    this.enabled = watch((s) => s.views.settings?.machines_on === true);
    this.open = watch((s) => s.views.navigation?.left_open === true);
    this.lights = watch((s) => Number(s.ui.traffic_lights) || 0);
    this.leftTab = watch((s) => s.views.desk?.left_tab);
    this.homeOpen = watch((s) => s.views.desk?.atlas_open === true);
    this.noPi = watch((s) => s.views.start?.everywhere.some((one) => one.harness === "pi" && one.state === "missing"));
    this.tab = watch((s) => s.ui.sidebar_tab ?? (OF_PROJECTS.has(s.views.desk?.left_tab) ? "projects" : "sessions"));
    this.core = watch((s) => /** @type {{detail?: string}} */ (s.ui.core)?.detail);
    this.selection = 0;
    this.sure = OverlayState.new("modal");
    this.pair = null;
    this.numbers = watch(numbersOf, shallow);

    // the search modal: one place to search and filter sessions, projects, saved sessions and chats
    this.text = store.getState().views.navigation?.filter?.text ?? "";
    this.echoes = [];
    this.searchModal = OverlayState.new("modal");
    this.searchScope = 0; // index into SEARCH_SCOPES
    this.searchOnly = NO_FILTER; // of what it finds alone: the lists behind it have filters of their own
    this.search = InputState.new("Search sessions, projects and chats…", this.text);
    this.search.on("change", (_, cx) => this.searched(cx));
    this.search.on("submit", () => this.openFirst());
    follow((s) => s.views.navigation?.filter?.text ?? "", (text) => this.filtered(text));
    follow((s) => s.views.navigation?.focus === "sidebar_filter", (asked) => asked && this.filterAsked());
    follow((s) => s.ui.bridge_search, (asked) => {
      if (asked) Promise.resolve().then(() => {
        setUi({ bridge_search: null });
        this.openSearch();
      });
    });
    if (store.getState().views.navigation?.focus === "sidebar_filter") this.filterAsked(); // it opened the left column

    this.menu = PaletteState.new();
    /** What the menu on screen offers. @type {ReturnType<typeof import("./menus.js").under>} */
    this.entries = [];
    this.prompt = new Prompt();
    this.info = new Info();

    this.folded = new Set(); // machines, sections and groups, by key
    const folds = (keys) => {
      for (const key of ["sessions", "chats"]) {
        if (keys?.includes(key)) this.folded.add(key);
        else this.folded.delete(key);
      }
    };
    folds(follow((s) => s.views.navigation?.folded, folds).value);
    /** The filters of the sections that the core has none for, once they are set. @type {Record<string, typeof KIND_FILTER>} */
    this.filters = {};
    this.expanded = new Set(); // projects, by id; never a path belonging to another machine
    const expand = (paths) => {
      for (const row of Object.values(store.getState().views.projects ?? {})) {
        if (machineOf(row.project)) continue;
        if (paths?.includes(row.folder)) this.expanded.add(row.project);
        else this.expanded.delete(row.project);
      }
    };
    expand(follow((s) => s.views.navigation?.expanded, expand).value);
    this.git = new Map(); // the checkouts of a project that was looked at, by its id
    this.limits = {};
    this.grouped = false; // by project
    this.dense = false;
    /** What Enter in the search does. @type {(() => void) | null} */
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
    if (!canSend("view.filter")) return;
    this.echoes.push(text);
    send({ type: "view.filter", text });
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
    if (canSend("view.filter")) this.echoes.push("");
    this.search.set_value("");
    send({ type: "view.filter", text: "" });
  }

  /** Filter projects and sessions: opens the unified search modal and gives it focus. */
  filterAsked() {
    // not from within a selector
    Promise.resolve().then(() => {
      if (store.getState().views.navigation?.focus !== "sidebar_filter") return;
      this.openSearch();
      void send({ type: "view.focus", widget: "" });
    });
  }

  /** What the lists are made from, for one draw. */
  read() {
    const v = this.state.value;
    const { workspaces, navigation, projects } = v;
    const filter = navigation?.filter;
    const machines = new Map((this.enabled.value ? workspaces?.machines ?? [] : []).map((one) => [one.machine, one]));
    const here = (id) => !machineOf(id) || machines.get(machineOf(id))?.state === "online";
    const seen = (id) => !machineOf(id) || machines.has(machineOf(id));
    const places = placesOf(Object.values(projects ?? {}).filter((row) => seen(row.project)), workspaces?.docks);
    const open = Object.values(v.sessions ?? {}).filter((s) => seen(s.session) && !isAtlas(v, s)).map((raw) => {
      const agent = agentIn(v, raw.main);
      return { ...raw, raw, agent, tool: agent?.harness, place: projects?.[raw.project], core: machines.get(machineOf(raw.session))?.core, runs: v.tabs?.[raw.main]?.shows.kind === "browser" ? ["browser", "Browser", "secondary"] : runsIn(v, raw) };
    });
    const saved = Object.values(v.history ?? {}).filter((s) => seen(s.conversation)).map((raw) => ({ ...raw, raw, place: projects?.[raw.project], tool: raw.harness, core: machines.get(machineOf(raw.conversation))?.core, runs: [iconOf(raw.harness), harnessName(v, raw.harness), "secondary"] }));
    const known = [...this.git.values()].filter(({ project }) => projects?.[project.project] === project).flatMap(({ rows }) => rows);
    const reachable = (s) => here(s.session);
    return {
      v, places, open, history: saved.filter((s) => s.project), chats: saved.filter((s) => !s.project),
      hidden: !!filter?.show_hidden, running: !!filter?.running, waiting: !!filter?.waiting, pinned: !!filter?.pinned,
      attention: navigation?.sidebar === "attention", query: this.search.value().trim(),
      machines, alone: machines.size === 0, grouped: this.grouped, host: workspaces?.here.name || "this Mac",
      branches: new Map([...known, ...(v.file_tree?.checkouts ?? [])].map((one) => [one.path, branchOf(one)])),
      may: canSend, online: reachable, waits: (s) => reachable(s) && isWaiting(s),
      reachable: (p) => !p.missing && here(p.project) && canSend("agent.start") && (machineOf(p.project) ? !!p.launch_revision : canSend("project.select")),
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
    return (this.state.value.workspaces?.recent ?? []).filter((row) => !row.missing).map((row) => ({ label: row.name, path: row.folder }));
  }

  addProject(cx) {
    if (canSend("project.add")) this.ask(cx, newProject(this.recentFolders()));
  }

  openFolder(cx) {
    if (!canSend("workspace.open")) return;
    this.ask(cx, {
      title: "Open folder in the IDE", label: "Folder", submit: "Open", folder: true, help: "It is not added to your projects.",
      offers: this.recentFolders(), make: (path) => ({ type: "workspace.open", path }),
    });
  }

  // ---- what is done ----

  /** From the projects back to the sessions. */
  back() {
    setUi({ sidebar_tab: null });
    // it was one of the core's own tabs that asked for the projects
    if (OF_PROJECTS.has(this.leftTab.value)) void send({ type: "view.left_tab", tab: "sessions", keep_layout: true });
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
    if (!current(s) || !canSend("session.focus")) return;
    const { ui } = store.getState();
    if (ui.jobs_open || ui.plugins_open || ui.atlas_open || ui.jobs_pending || ui.plugins_pending) {
      setUi({ jobs_open: false, plugins_open: false, atlas_open: false, jobs_pending: null, plugins_pending: null });
      if (ui.jobs_pending || ui.plugins_pending) void send({ type: "view.left_tab", tab: "sessions", keep_layout: true });
    }
    const session = s.session;
    const agent = s.agent;
    const visit = ++this.selection;
    void send({ type: "session.focus", session }).then((ended) => {
      if (visit !== this.selection || !went(ended) || agent?.activity.state !== "exited") return;
      const { views } = store.getState();
      if (views.desk?.session === session && agentIn(views, s.main) === agent && views.sessions?.[session]?.main === s.main) void send({ type: "agent.resume", what: { kind: "agent", agent: agent.agent } });
    });
  }

  showAll() {
    void send({ type: "view.filter", running: false, waiting: false, pinned: false });
    if (this.state.value.navigation?.sidebar === "attention") void send({ type: "view.sidebar", view: "projects" });
  }

  selectProject(cx, project) {
    if (!current(project) || !canSend("project.select")) return;
    this.selection++;
    void send({ type: "project.select", project: project.project });
    this.look(cx, project);
  }

  expand(cx, project) {
    if (!current(project)) return;
    toggled(this.expanded, project.project);
    const expanded = this.expanded.has(project.project);
    if (!machineOf(project.project)) void send({ type: "view.expand_row", path: project.folder, expanded });
    if (expanded) this.look(cx, project);
    cx.notify();
  }

  look(cx, project) {
    const scan = { project, rows: this.checkoutsOf(project) };
    this.git.set(project.project, scan);
    const wanted = () => this.git.get(project.project) === scan && current(project);
    cx.spawn(async (cx) => {
      await lookAt(cx, project, wanted, (rows) => {
        scan.rows = rows;
        cx.notify();
      });
    });
  }

  checkoutsOf(project) {
    if (machineOf(project.project)) return [];
    const live = this.state.value.file_tree?.checkouts ?? [];
    const scan = this.git.get(project.project);
    return live.some((one) => one.path === project.folder) ? live : scan?.project === project ? scan.rows : [];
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
    if (key === "sessions" || key === "chats") void send({ type: "view.fold", section: key, folded: this.folded.has(key) });
  }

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
    const { v, places, machines, branches, may } = at;
    const key = `session-${s.session}`;
    const [host, place, title, online] = [machines.get(machineOf(s.session)), places.get(s.project), titleOf(s), at.online(s)];
    const [icon, runs, ink] = harness(s);
    const selected = s.session === v.desk?.session && !v.desk?.atlas_open;
    const [word, mark] = [statusOf(s, online)[1], markOf(s, online)];
    const branch = (!machineOf(s.session) ? branches.get(s.folder) : undefined) ?? (s.folder && s.folder !== place?.project.folder ? s.folder.split("/").findLast(Boolean) : "");
    // a state that is no pill is here, but for that nothing goes on
    const state = !mark && !["Idle", "Done"].includes(word) && !(!online && under.includes(host?.name)) && word;
    const about = [host?.name, place?.name ?? "Chats", branch].filter((one) => one && !under.includes(one));
    const menu = () => sessionMenu(this, at, s);
    const buttons = [
      ...(s.conversation && may("conversation.info")
        ? [IconButton.new(`info-${key}`, "info", `Session info of ${title}`).size("sm").on_click(inner((cx) => this.showInfo(cx, s)))]
        : []),
      this.more(key, title, menu),
    ];
    const first = Row.new()
      .spacing("xs")
      .when(isAsking(s, online), (line) => line.child(Icon.new("circle-alert").size("sm").ink("warning")))
      .child(Tooltip.new(title).flex_1().min_w_0().child(Text.new(title).weight(selected ? "semibold" : s.unseen ? "medium" : "normal").ink(selected ? "accent" : "primary")))
      .when(this.dense && !!mark, (line) => line.child(StatusPill.new(...mark)))
      .children(this.dense ? buttons : []);
    const second = Row.new()
      .spacing("xs")
      .when(!!mark, (line) => line.child(StatusPill.new(...mark)))
      .child(quiet([state, ...about, s.hidden && "Hidden"].filter(Boolean).join(" · ") || runs).flex_1().min_w_0())
      .when(s.unsent_comments > 0, (line) => line.child(Badge.new(count(s.unsent_comments, "comment")).tone("accent")))
      .when(pinned(s), (line) => line.child(Icon.new("star-fill").size("sm").ink("muted")))
      .children(buttons);
    const row = Row.new()
      .spacing("sm")
      .inset("sm", "xs")
      .label(`${title}, ${runs}, ${word}`)
      .selected(selected)
      .disabled(!online || !may("session.focus"))
      .on_click(() => this.focusSession(s))
      .child(Icon.new(icon).ink(online ? ink : "muted"))
      .child(Stack.new().flex_1().min_w_0().child(first).when(!this.dense, (lines) => lines.child(second)));
    return this.withMenu(row, menu);
  }

  savedRow(at, s) {
    const [key, place, title] = [`saved-${s.conversation}`, at.places.get(s.project), titleOf(s)];
    const [icon, runs] = harness(s);
    const menu = () => savedMenu(this, at, s);
    const row = Row.new()
      .spacing("sm")
      .inset("sm", "xs")
      .label(`Resume ${title}, ${runs}`)
      .disabled(!!s.gone || !at.may("session.open") || !current(s))
      .on_click(() => this.resume(s))
      .child(Icon.new(icon).ink("muted"))
      .child(Text.new(title).ink("secondary").flex_1())
      .when(pinned(s), (line) => line.child(Icon.new("star-fill").size("sm").ink("muted")))
      .child(quiet(s.gone ? "Missing" : [place?.name, ago(s.changed / 1000)].filter(Boolean).join(" · ")).max_w("45%").flex_none())
      .child(this.more(key, title, menu));
    return this.withMenu(row, menu);
  }

  resume(s) {
    if (!s.gone && current(s)) void send({ type: "session.open", conversation: s.conversation, ...(s.project && { project: s.project }) });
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
      .map(([key, title, all]) => ({ key, title, rows: savedSessions(all, { ...at, sort: at.v.navigation?.sort.sessions }) }))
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
   */
  kind(at, prefix, kind, title, open) {
    const key = prefix + kind;
    const core = kind === "sessions";
    const filter = core ? at : (this.filters[key] ?? KIND_FILTER);
    if (!open.some((s) => core || filter.hidden || !s.hidden || isUrgent(s, at.online(s)))) return [];
    const fit = shownSessions({ ...at, ...filter, open });
    const rows = core ? fit : ranked(fit, filter.sort, [], at.online).filter((s) => !filter.attention || needsUser(s, at.online(s)));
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
            ? this.groups(at, groupsOf(rows, { ...at, sort: at.v.navigation?.sort.sessions ?? "recent", prefix }), under)
            : [...rows.filter((s) => pinned(s)), ...rows.filter((s) => !pinned(s))].map((s) => this.sessionRow(at, s, [...under, title]));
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
    const lost = this.lostFilters(at, tree, at.alone ? tree : shown.filter(({ machine }) => !this.folded.has(`machine-${machine.machine}`)));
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
  noSessions(at, some, clearing = (_) => this.showAll()) {
    const start = Button.new("empty-new").label("New session").icon("plus").variant("primary").disabled(!at.may("agent.start")).on_click(() => { if (canSend("agent.start")) setUi({ new_menu_open: true }); });
    const clear = Button.new("empty-clear").label("Clear filters").on_click((_, cx) => clearing(cx));
    const show = Button.new("empty-hidden").label("Show hidden").disabled(!at.may("view.filter")).on_click(() => void send({ type: "view.filter", show_hidden: true }));
    if (!at.v.sessions) return this.empty("Waiting for Deckhand", "circle-alert", this.core.value || "The sessions come with its background core.", null);
    if (isNarrowed(at)) return this.empty("No matching sessions", "search", "No open session fits this filter.", clear);
    if (some && !at.hidden) return this.empty("Every session is hidden", "eye-off", "They run on. Show them to get back to them.", show);
    // The Deck beside this list already explains how to start. Leave room for the Bridge destinations.
    return Stack.new().h(80).flex_none().child(EmptyState.new("No open sessions").action(start.size("sm")));
  }

  // ---- machines ----

  machineAct(cx, row) {
    if (!current(row)) return;
    const type = machineAction(row)?.[2];
    if (!type || !canSend(type)) return;
    if (type === "machine.repair") {
      this.pair = { ...repair(row), row };
      this.sure.open();
      cx.notify();
    } else void send({ type, machine: row.machine, ...(row.state === "updating" && { cancel: true }) });
  }

  question() {
    const { pair } = this;
    return ConfirmModal.new(this.sure, pair?.title ?? "", pair?.message ?? "").danger().confirm_label(pair?.yes ?? "Replace key").on_confirm(() => {
      if (!pair || this.pair !== pair || !current(pair.row)) return;
      this.pair = null;
      void send(pair.command);
    }).on_close(() => { if (this.pair === pair) this.pair = null; });
  }

  /** A machine: how it is, what gets it on, and what is open there. Folded, what waits for the user stays. */
  machine(at, { machine, parts }) {
    const { machine: no, name, state: status } = machine;
    const key = `machine-${no}`;
    const [folded, online, request, label] = [this.folded.has(key), status === "online" || !no, machineAction(machine), no ? status[0].toUpperCase() + status.slice(1).replaceAll("_", " ") : "This Mac"];
    const n = parts.reduce((sum, { rows }) => sum + rows.length, 0);
    const why = machine.problem;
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
      .child(Icon.new(!!no ? "server" : "laptop").size("sm").ink(online ? "success" : ink))
      .child(Text.new(name).size("sm").weight("semibold").min_w_0())
      .when(n > 0, (row) => row.child(quiet(String(n)).flex_none()))
      .child(!!no && !online ? Tooltip.new([label, why].filter(Boolean).join(": ")).child(state).flex_1().min_w_0() : state)
      .when(!!request, (row) => row.child(IconButton.new(`act-${key}`, request[1], `${name}: ${request[0]}`).size("sm").disabled(!at.may(request[2])).on_click(inner((cx) => this.machineAct(cx, machine)))))
      .when(!!no, (row) => row.child(this.more(key, name, menu)));
    const inside = folded ? parts.flatMap(({ waiting }) => waiting.map((s) => this.sessionRow(at, s, [name]))) : [...this.machineNote(at, machine, why, parts.length > 0), ...parts.map(({ draw }) => draw([name]))];
    return Stack.new().spacing("xxs").child(!!no ? this.withMenu(line, menu) : line).when(inside.length > 0, (part) => part.child(nest(...inside)));
  }

  /** What there is to say of a machine, and that nothing is open there: a line each. */
  machineNote(at, machine, why, some) {
    const { machine: no, name, state: status } = machine;
    const bad = ["warning", "danger"].includes(machineTone(machine));
    const said = why ? [Row.new().inset("sm", "xs").child(Text.new(why).size("xs").ink(bad ? "warning" : "muted").wrap().flex_1().min_w_0())] : [];
    // why it is not there says that nothing is open too
    if (some || (why && status !== "online")) return said;
    // one without a project has nothing to start a session in
    const bare = status === "online" && no && ![...at.places.values()].some(({ project }) => machineOf(project.project) === no);
    return [
      ...said,
      Row.new()
        .spacing("xs")
        .inset("sm", "xs")
        .child(quiet(!no || status === "online" ? "Nothing open" : "Not connected yet").flex_1())
        .when(!!bare, (row) => row.child(IconButton.new(`folder-machine-${no}`, "plus", `Add folder on ${name}…`).size("sm").disabled(!at.may("project.add")).on_click((_, cx) => this.ask(cx, newFolder(machine))))),
    ];
  }

  // ---- projects ----

  /** `alone`: without what is under it, as a search has it. */
  projectRow(at, row, alone = false) {
    const { project, dock, name, sessions, needs } = row;
    const key = `project-${project.project}`;
    const [checkouts, open, selected] = [this.checkoutsOf(project), !alone && this.expanded.has(project.project), project.project === at.v.desk?.project];
    const menu = () => projectMenu(this, at, project, name);
    const own = checkouts.find((one) => one.path === project.folder);
    const about = own ? [branchOf(own), ...gitNotes({ dirty: own.work?.changed, ...own.work })] : [project.branch, project.folder];
    const first = Row.new()
      .spacing("xs")
      .child(Text.new(name).weight(selected ? "medium" : "normal").flex_1())
      .when(!!project.missing, (line) => line.child(StatusPill.new("danger", "Missing")))
      .when(needs > 0, (line) => line.child(Badge.new(`${needs} waiting`).tone("warning")))
      .when(sessions.length > 0, (line) => line.child(Badge.new(String(sessions.length)).tone(selected ? "accent" : "neutral")));
    const second = Row.new()
      .spacing("xxs")
      .when(!!own, (line) => line.child(Icon.new("worktree").size("sm").ink("muted")))
      .child(quiet([at.machines.get(machineOf(project.project))?.name, ...about].filter(Boolean).join(" · ")).ink(own?.work?.changed > 0 ? "warning" : "muted").flex_1())
      .when(pinned(project), (line) => line.child(Icon.new("star-fill").size("sm").ink("muted")))
      .when(!!dock, (line) => line.child(IconButton.new(`dock-${key}`, "dry-dock", "Open the Dry Docks").size("sm").on_click(inner(() => setUi({ dry_dock_open: true })))))
      .child(IconButton.new(`new-${key}`, "plus", `New session in ${name}`).size("sm").disabled(!at.reachable(project)).on_click(inner(() => void startIn(this, at, project))))
      .child(this.more(key, name, menu));
    const shown = Row.new()
      .spacing("xs")
      .inset("xs", "xs")
      .label(name)
      .selected(selected)
      .disabled(!at.may("project.select") || !current(project))
      .on_click((_, cx) => this.selectProject(cx, project))
      .when(!alone, (line) => line.child(IconButton.new(`expand-${key}`, open ? "chevron-down" : "chevron-right", open ? "Fold" : "Show sessions and checkouts").size("sm").on_click(inner((cx) => this.expand(cx, project)))))
      .child(dock ? dockIcon() : Icon.new("folder").ink(selected ? "accent" : "secondary"))
      .child(Stack.new().flex_1().min_w_0().child(first).child(second));
    const line = this.withMenu(shown, menu);
    if (!open) return line;
    const saved = savedSessions(at.history.filter((s) => s.project === project.project), { places: at.places, query: "", pinned: false, hidden: at.hidden }).slice(0, FEW);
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
    const { path, work, git, can_remove } = checkout;
    const usable = !git?.missing && !git?.bare && !checkout.removing;
    const notes = [git?.missing && "missing", git?.locked && "locked", work?.merged && "merged", checkout.not_removed, ...gitNotes({ dirty: work?.changed, ...work })].filter(Boolean).join(" · ");
    const valid = () => current(project) && this.checkoutsOf(project).includes(checkout);
    const cleanUp = (cx) => {
      if (!valid() || !can_remove || !canSend("worktree.remove")) return;
      cx.spawn(async (cx) => {
        if (went(await send({ type: "worktree.remove", path })) && current(project)) this.look(cx, project);
      });
    };
    const start = () => { if (valid() && usable) void send({ type: "worktree.session", project: project.project, path, harness: "pi" }); };
    return Row.new()
      .spacing("sm")
      .inset("sm", "xs")
      .label(`Browse ${branchOf(checkout)}`)
      .disabled(!usable || !canSend("file_tree.set_root"))
      .on_click(() => { if (valid() && usable) void browse(project, path); })
      .child(Icon.new("worktree").ink("muted"))
      .child(Text.new(branchOf(checkout)).size("sm").mono().flex_1())
      .when(notes !== "", (row) => row.child(quiet(notes).ink(checkout.not_removed ? "danger" : work?.changed > 0 ? "warning" : "muted").flex_none()))
      .when(can_remove, (row) => row.child(IconButton.new(`clean-${project.project}-${path}`, "delete", "Remove the merged worktree and its branch").size("sm").disabled(!canSend("worktree.remove")).on_click(inner(cleanUp))))
      .when(usable, (row) => row.child(IconButton.new(`work-${project.project}-${path}`, "plus", "New pi session here").size("sm").disabled(!canSend("worktree.session")).on_click(inner(start))));
  }

  folders(at) {
    const folders = at.v.workspaces?.recent ?? [];
    if (folders.length === 0) return [];
    const rows = folders.map((folder) => {
      const { name: label, folder: path, missing } = folder;
      const menu = () => folderMenu(this, at, folder);
      const row = Row.new()
        .spacing("sm")
        .inset("sm", "xs")
        .label(`Open ${label} in the IDE`)
        .disabled(!!missing || !canSend("workspace.open"))
        .on_click(() => { if (!missing && current(folder)) void send({ type: "workspace.open", path }); })
        .child(Icon.new("folder-open").ink("muted"))
        .child(Text.new(label).flex_none())
        .child(quiet(missing ? "Missing" : path).flex_1())
        .child(this.more(`folder-${path}`, label, menu));
      return this.withMenu(row, menu);
    });
    return [Stack.new().spacing("xxs").child(this.heading("folders", "Folders", folders.length)).children(this.folded.has("folders") ? [] : rows)];
  }

  projectList(at) {
    const items = at.v.projects;
    const sort = at.v.navigation?.sort.projects;
    const missing = Object.values(items ?? {}).filter((row) => row.missing && !machineOf(row.project));
    const forget = () => {
      if (missing.length && missing.every(current)) void send({ type: "project.forget_missing", which: { projects: [missing[0].project, ...missing.slice(1).map((row) => row.project)] } });
    };
    const rows = projectRows({ ...at, machine: "all", sort });
    const add = (id) => Button.new(id).label("Add project").icon("plus").disabled(!at.may("project.add")).on_click((_, cx) => this.addProject(cx));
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
          .child(this.filterButton("projects", "Projects", at.hidden ? "Hidden too" : "", () => projectsFilter(this.read(), at.v.navigation?.sort.projects ?? "recent")))
          .child(IconButton.new("rescan", "refresh-cw", "Look for projects again").size("sm").disabled(!canSend("project.rescan")).on_click(() => void send({ type: "project.rescan" })))
          .child(add("add-project").size("sm")),
      )
      .when(missing.length > 0, (part) =>
        part.child(
          Row.new()
            .flex_none()
            .spacing("xs")
            .inset("sm", "xs")
            .child(Icon.new("triangle-alert").size("sm").ink("warning"))
            .child(Text.new("Some projects' folders are gone").size("sm").ink("secondary").flex_1())
            .child(Button.new("forget-missing").label("Forget missing").size("sm").disabled(!canSend("project.forget_missing")).on_click(forget)),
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
    const { v, query, attention, running, waiting, pinned: onlyPinned, hidden } = at;
    const active = isNarrowed(at) || hidden || query !== "" || scope !== 0;
    const want = (i) => scope === 0 || scope === i;
    const open = want(1) ? ranked(shownSessions(at), v.navigation?.sort.sessions ?? "recent", v.navigation?.open, at.online).filter((s) => !attention || needsUser(s, at.online(s))) : [];
    const projects = want(2) && !running && !waiting && !attention ? projectRows({ ...at, machine: "all", sort: at.v.navigation?.sort.projects }).filter(({ project }) => !onlyPinned || pinned(project)) : [];
    const saved = want(3) || want(4)
      ? this.saved(at).filter(({ key }) => (key === "saved" && want(3)) || (key === "chats" && want(4)))
      : [];
    const resumable = saved.flatMap(({ rows }) => rows).find((s) => !s.gone);
    this.first = open[0]
      ? () => this.focusSession(open[0])
      : projects[0]
        ? () => { if (current(projects[0].project)) void send({ type: "project.select", project: projects[0].project.project }); }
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
    const host = at.machines.get(machineOf(s.session));
    const mark = markOf(s, at.online(s));
    const about = [host?.name, place?.name ?? "Chats"].filter(Boolean).join(" · ");
    return Row.new()
      .spacing("sm")
      .inset("sm", "xs")
      .label(`${titleOf(s)}, ${runs}`)
      .selected(s.session === at.v.desk?.session && !at.v.desk?.atlas_open)
      .disabled(!at.may("session.focus") || !at.online(s))
      .on_click(goAndClose(() => this.focusSession(s)))
      .child(Icon.new(icon).size("sm").ink(ink))
      .child(Stack.new().flex_1().min_w_0().child(Text.new(titleOf(s)).size("sm").weight("medium")).when(about !== "", (el) => el.child(quiet(about))))
      .when(Boolean(mark), (row) => row.child(StatusPill.new(...mark)))
      .when(pinned(s), (row) => row.child(Icon.new("star-fill").size("sm").ink("muted")));
  }

  searchProjectRow(at, { project, name, sessions }, goAndClose) {
    const host = at.machines.get(machineOf(project.project));
    const about = [host?.name, project.folder, sessions.length > 0 && `${sessions.length} open`].filter(Boolean).join(" · ");
    return Row.new()
      .spacing("sm")
      .inset("sm", "xs")
      .label(name)
      .disabled(!at.may("project.select") || !current(project))
      .on_click(goAndClose(() => { if (current(project)) void send({ type: "project.select", project: project.project }); }))
      .child(Icon.new(project.missing ? "circle-alert" : "folder").size("sm").ink(project.missing ? "warning" : "accent"))
      .child(Stack.new().flex_1().min_w_0().child(Text.new(name).size("sm").weight("medium")).when(about !== "", (el) => el.child(quiet(about))))
      .when(pinned(project), (row) => row.child(Icon.new("star-fill").size("sm").ink("muted")));
  }

  searchSavedRow(at, key, s, goAndClose) {
    const [icon, runs, ink] = harness(s);
    const place = at.places.get(s.project);
    const about = [key === "chats" ? "Chat" : place?.name, ago(s.changed / 1000)].filter(Boolean).join(" · ");
    return Row.new()
      .spacing("sm")
      .inset("sm", "xs")
      .label(`${titleOf(s)}, ${runs}`)
      .disabled(s.gone || !at.may("session.open") || !current(s))
      .on_click(goAndClose(() => this.resume(s)))
      .child(Icon.new(icon).size("sm").ink(ink))
      .child(Stack.new().flex_1().min_w_0().child(Text.new(titleOf(s)).size("sm")).when(about !== "", (el) => el.child(quiet(about))))
      .when(pinned(s), (row) => row.child(Icon.new("star-fill").size("sm").ink("muted")));
  }

  header(at) {
    const { inbox, unread, approvals } = this.numbers.value;
    const agent = at.v.atlas?.name || "Atlas";
    const lights = this.lights.value;
    const title = lights ? Stack.new().h(28).flex_none() : Row.new().spacing("xs").flex_wrap()
      .child(BrandMark.new().size("md"))
      .child(Text.new("Deckhand").weight("semibold").flex_none())
      .child(IconButton.new("search-open", "search", "Search sessions, projects and chats").size("sm").on_click((_, cx) => this.openSearch(cx)))
      .child(Row.new().spacing("xs").flex_none().ml_auto()
        .child(IconButton.new("bell", "bell", bellTip(this.numbers.value)).on_click(() => run("notifications")))
        .when(unread + approvals > 0, (el) => el.child(Badge.new(short(unread + approvals)).tone(approvals > 0 ? "warning" : "accent")))
        .child(IconButton.new("hide-bridge", "panel-left", "Hide Bridge").on_click(() => run("toggle_left"))));
    return Stack.new()
      .flex_none()
      .spacing("sm")
      .inset("sm")
      .child(title)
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
  nav(at) {
    const { jobs, jobsUnread, mods, modsNeed, running, failed } = this.numbers.value;
    const left = this.leftTab.value;
    const page = (tab) => () => {
      if (!canSend("view.left_tab")) return;
      if (tab === "all_jobs") setUi({ jobs_open: true, jobs_pending: true, plugins_open: false, atlas_open: false });
      else if (tab === "plugins") setUi({ plugins_open: true, plugins_pending: true, jobs_open: false, atlas_open: false });
      else if (tab === "services") setUi({ jobs_open: false, plugins_open: false, atlas_open: false });
      void send({ type: "view.left_tab", tab, keep_layout: true });
    };
    const docks = (at.v.workspaces?.docks ?? []).length;
    const projects = projectCount(at.places, at.hidden);
    const machines = at.machines.size;
    const chats = at.chats.length + at.open.filter((s) => !s.project && s.main).length;
    /** @typedef {Parameters<ReturnType<typeof Icon.new>["ink"]>[0]} Ink */
    /** @type {(icon: string, ink: Ink, label: string, n: number, go: (cx: import("gpui-kit").Context) => void, more?: { on?: boolean, mark?: false | [Ink, string], fresh?: boolean, end?: ReturnType<typeof quiet>[] }) => ReturnType<typeof Row.new>} */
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
        .when(!!mark, (row) => row.child(Icon.new("circle-alert").size("sm").ink(mark ? mark[0] : "muted")))
        .when(n > 0, (row) => row.child(fresh ? Badge.new(short(n)).tone("accent") : quiet(short(n)).mono()))
        .children(end);
    return Stack.new()
      .flex_none()
      .inset("xs")
      .child(Area.new("dock").child(item("dry-dock", "accent", "Dry Docks", docks, () => setUi({ dry_dock_open: true }))))
      .child(item("folder", "accent", "Projects", projects, () => run("show_projects")))
      .child(item("inbox", "link", "Chats", chats, () => run("show_chats")))
      .child(item("server", "info", "Machines", machines, () => setUi({ machines_open: true })))
      .child(item("folder-open", "link", "Open in IDE", 0, (cx) => this.openFolder(cx)))
      .child(item("calendar", "warning", "All jobs", jobs, page("all_jobs"), { on: left === "all_jobs", fresh: jobsUnread > 0 }))
      .child(item("palette", "info", "Mods", mods, page("plugins"), { on: left === "plugins", mark: modsNeed > 0 && ["warning", modsNeed === 1 ? "1 needs you" : `${modsNeed} need you`] }))
      .child(item("network", "success", "Services", running, page("services"), { on: left === "services", mark: failed > 0 && ["danger", `${failed} failed`] }))
      .child(item("chart-pie", "accent", "Usage", 0, () => run("usage_page")))
      .child(Divider.new())
      .child(item("settings", "muted", "Global settings", 0, () => run("settings"), { end: [quiet("⌘,")] }));
  }

  /** The column while it is shut. */
  rail(at) {
    const { needing, inbox, unread, approvals } = this.numbers.value;
    const agent = at.v.atlas?.name || "Atlas";
    /** @type {(icon: string, label: string, go: (cx: import("gpui-kit").Context) => void, ink?: Parameters<ReturnType<typeof Icon.new>["ink"]>[0], on?: boolean) => ReturnType<typeof Tooltip.new>} */
    const item = (icon, label, go, ink = "secondary", on = false) =>
      Tooltip.new(label).child(Row.new().justify("center").inset("sm").label(label).selected(on).on_click((_, cx) => go(cx)).child(Icon.new(icon).ink(ink)));
    const icons = Stack.new()
      .flex_1()
      .spacing("xs")
      .inset("xs", "sm")
      .when(!this.lights.value, (rail) => rail.child(item("panel-left", "Show Bridge, ⌘B", () => run("toggle_left"))).child(Divider.new()))
      .child(item("plus", "New…", (cx) => this.openMenu(cx, newMenu(this, at)), "accent"))
      .when(!this.noPi.value, (el) => el.child(Area.new("atlas").child(item("bot", inbox > 0 ? `${agent}, ${inbox} for you` : agent, () => run("toggle_agent"), "accent", this.homeOpen.value))))
      .when(!this.lights.value, (rail) => rail.child(item("search", "Search sessions, projects and chats", (cx) => this.openSearch(cx))))
      .child(item("folder", "Projects", () => run("show_projects"), "accent"))
      .child(item("layout-dashboard", needing > 0 ? `Fleet, ${needYou(needing)}` : "Fleet", () => setUi({ fleet_open: true }), needing > 0 ? "warning" : "secondary"))
      .child(Stack.new().flex_1())
      .when(!this.lights.value, (rail) => rail.child(item("bell", bellTip(this.numbers.value), () => run("notifications"), approvals > 0 ? "warning" : unread > 0 ? "accent" : "secondary")))
      .child(item("settings", "Global settings, ⌘,", () => run("settings")))
      .child(Stack.new().flex_none().inset("sm")); // keep the last action above the host's override label
    // Continue the workspace border across the full rail, outside the icons' padding.
    return this.lights.value ? [Stack.new().h(44).flex_none(), Divider.new(), icons] : [icons];
  }

  bridge(at) {
    const tab = this.tab.value === "projects" ? "projects" : "sessions";
    return [this.header(at), ...(at.v.offline ? [StatusPill.new("warning", "Not connected: this is how it was.")] : []), tab === "projects" ? this.projectList(at) : this.sessionList(at), Divider.new(), this.nav(at)];
  }

  /** Folders of the Finder become projects. Files alone open, as they do anywhere else. */
  async dropped(folders, files) {
    for (const folder of folders) await send({ type: "project.add", what: { kind: "folder", folder } });
    if (folders.length === 0) for (const path of files) await send({ type: "workspace.open", path });
  }

  render(cx) {
    const found = this.read();
    const { entries } = this;
    const at = { ...found, query: "" }; // what is typed is for the search alone
    this.first = null;
    return Panel.new()
      .w_full()
      .h_full()
      .child(
        DropArea.new("sidebar-drop")
          .on_outside((folders, files) => void this.dropped(folders, files))
          .child(sidebarGround(cx.theme().colors).children(this.open.value ? this.bridge(at) : this.rail(at))),
      )
      .child(this.searchDialog(found))
      .child(CommandPalette.new(this.menu).on_run((id, cx) => { if (entries === this.entries) this.choose(id, cx); }))
      .child(this.prompt.draw())
      .child(this.question())
      .child(this.info.draw(at.v.atlas?.name || "Atlas"));
  }
}
