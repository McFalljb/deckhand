// The left column. Open it is the Bridge: the way to something new, the sessions or the projects under one
// filter, and the other pages below them. Shut it is a rail of icons. The lists are made in model.js, what
// the menus offer in menus.js, and the dialogs are in dialogs.js.

import { View } from "gpui-kit";
import { Badge, Button, CommandPalette, Divider, EmptyState, Icon, IconButton, InputState, PaletteState, Panel, Row, ScrollArea, SearchInput, Stack, StatusPill, Text, Tooltip } from "deckhand-ui";
import { run, setUi, store, watch } from "deckhand";
import { shallow } from "../../lib/store.js";
import { browse, count, follow, inner, lookAt, send, short, startIn } from "./act.js";
import { Info, Prompt } from "./dialogs.js";
import { addFolder, bridgeMenu, filterMenu, folderMenu, machineMenu, newChat, newMenu, newProject, projectMenu, savedMenu, sessionMenu } from "./menus.js";
import {
  ago, branchOf, gitNotes, harness, isAsking, isWaiting, machineCommand, machineTone, markOf, matchingSaved, placesOf, projectCount, projectRows, ranked, savedId, savedSessions, sessionTree,
  shownSessions, statusOf, titleOf,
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
    jobs: jobs.items?.length ?? tabs?.job_count ?? 0,
    jobsUnread: jobs.unread ?? 0,
    mods: mods.length,
    modsNeed: mods.filter((mod) => mod.needs_you).length,
    running: having("running"),
    failed: having("failed"),
  };
}

const quiet = (text) => Text.new(text).size("xs").ink("muted");
const needYou = (n) => (n === 1 ? "1 needs you" : `${n} need you`);
const toggled = (set, key) => (set.delete(key) ? set : set.add(key));

export default class Sidebar extends View {
  init() {
    this.sessions = watch((s) => pick(s.sessions, SESSIONS), shallow);
    this.workspaces = watch((s) => pick(s.workspaces, WORKSPACES), shallow);
    this.open = watch((s) => s.desk.left_open === true); // as the layout has it: until the core says so there is room for the rail only
    this.leftTab = watch((s) => s.desk.left_tab);
    this.homeOpen = watch((s) => s.desk.home_open === true);
    this.tab = watch((s) => s.ui.sidebar_tab ?? (OF_PROJECTS.has(s.desk.left_tab) ? "projects" : "sessions"));
    this.core = watch((s) => /** @type {any} */ (s.ui.core)?.detail);
    this.checkouts = watch((s) => s.files?.worktrees); // of the project on screen, as they change
    this.linked = watch((s) => /** @type {any} */ (s.settings).machines?.items); // why a machine is not there
    this.numbers = watch(numbersOf, shallow);

    // the filter is the core's too: what was typed goes there, and what came from elsewhere is shown
    this.text = store.getState().sessions.filter ?? "";
    this.echoes = [];
    this.search = InputState.new("Search", this.text);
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

    this.folded = new Set(["saved", "chats"]); // sections, by key
    this.expanded = new Set(); // projects, by id
    this.git = new Map(); // the checkouts of a project that was looked at, by its id
    this.limit = PAGE;
    this.grouped = false;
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

  /** What the lists are made from, for one draw. */
  read() {
    const { machines = [], machines_enabled = false, items, docks, allowed = {}, host } = this.workspaces.value;
    const sessions = this.sessions.value;
    const known = [...[...this.git.values()].flat(), ...(this.checkouts.value ?? [])]; // the last of a path wins: the live one
    const linked = new Map((machines_enabled ? machines : []).map((one) => [one.no, one]));
    const there = (no) => !no || linked.get(no)?.status === "online";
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
      host: host || "this Mac",
      branches: new Map(known.map((one) => [one.path, branchOf(one)])),
      may: (type) => allowed[type] !== false,
      online: (s) => there(s.machine),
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
      title: "Open folder in the IDE", label: "Folder", submit: "Open", help: "Its full path. It is not added to your projects.",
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
    if (this.text.trim()) this.first?.();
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

  /** Takes every filter away; `more` goes with it. */
  showAll(more = {}) {
    send({ type: "set_filter", running: false, waiting: false, pinned: false, ...more });
    if (this.sessions.value.view === "attention") send({ type: "set_sidebar_view", view: "projects" });
  }

  clearFilters(cx) {
    this.text = "";
    this.search.set_value("");
    this.showAll({ text: "" });
    cx.notify();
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
  showMore(key, total) {
    if (total <= this.limit) return [];
    return [Button.new(`show-more-${key}`).label(`Show more (${total - this.limit})`).size("sm").variant("ghost").on_click((_, cx) => this.set(cx, { limit: this.limit + PAGE }))];
  }

  empty(title, icon, text, action) {
    return Stack.new().h(200).flex_none().child(EmptyState.new(title).icon(icon).description(text).when(!!action, (empty) => empty.action(action)));
  }

  // ---- sessions ----

  /** `under`: what the section it is in says already. */
  sessionRow(at, s, under = []) {
    const { sessions, places, machines, branches, may } = at;
    const key = `session-${s.id}`;
    const [host, place, title, online] = [machines.get(s.machine), places.get(s.project), titleOf(s), at.online(s)];
    const [icon, runs, ink] = harness(s);
    const current = s.id === sessions.current && !sessions.global_view;
    const [word, mark] = [statusOf(s, online)[1], markOf(s, online)];
    const branch = branches.get(s.cwd) ?? (s.cwd && s.cwd !== place?.project.cwd ? s.cwd.split("/").findLast(Boolean) : "");
    // a state that is no pill is here, but for that nothing goes on
    const state = !mark && !["Idle", "Done"].includes(word) && word;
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
      .child(Text.new(title).weight(current || s.unseen ? "medium" : "normal").flex_1())
      .when(!!mark, (line) => line.child(StatusPill.new(...mark)))
      .children(this.dense ? buttons : []);
    const second = Row.new()
      .spacing("xxs")
      .child(quiet([state, ...about, s.hidden && "Hidden"].filter(Boolean).join(" · ") || runs).flex_1())
      .when(s.comments > 0, (line) => line.child(Badge.new(count(s.comments, "comment")).tone("accent")))
      .when(!!s.pinned, (line) => line.child(Icon.new("star-fill").size("sm").ink("muted")))
      .children(buttons);
    return Row.new()
      .spacing("sm")
      .inset("sm", "xs")
      .label(`${title}, ${runs}, ${word}`)
      .selected(current)
      .on_click(() => this.focusSession(s))
      .child(Icon.new(icon).ink(online ? ink : "muted"))
      .child(Stack.new().flex_1().min_w_0().child(first).when(!this.dense, (lines) => lines.child(second)));
  }

  savedRow(at, s) {
    const [key, place, title] = [`saved-${s.id}`, at.places.get(s.project_id), titleOf(s)];
    const [icon, runs] = harness(s);
    return Row.new()
      .spacing("sm")
      .inset("sm", "xs")
      .label(`Resume ${title}, ${runs}`)
      .disabled(!!s.gone)
      .on_click(() => this.resume(s))
      .child(Icon.new(icon).ink("muted"))
      .child(Text.new(title).ink("secondary").flex_1())
      .when(!!s.pinned, (line) => line.child(Icon.new("star-fill").size("sm").ink("muted")))
      .child(quiet(s.gone ? "Missing" : [place?.name, ago(s.updated_ts)].filter(Boolean).join(" · ")).max_w("45%").flex_none())
      .child(this.more(key, title, () => savedMenu(this, at, s)));
  }

  resume(s) {
    send({ type: "open_session", project_id: s.project_id, pi_session_id: savedId(s) });
  }

  /** Rows under a heading. What waits for the user is never folded away. */
  section(at, /** @type {import("./model.js").Group} */ group, under = []) {
    const { key, title, rows, project } = group;
    const folded = this.folded.has(key);
    const actions = project ? [this.more(`group-${key}`, title, () => projectMenu(this, at, project, title))] : [];
    return Stack.new()
      .spacing("xxs")
      .child(this.heading(key, title, rows.length, ...actions))
      .children(rows.filter((s) => !folded || isWaiting(s)).map((s) => this.sessionRow(at, s, [...under, title])));
  }

  /** The saved sessions and the saved chats, for as far as the filters are about them. */
  saved(at, sortFolded = true) {
    // a saved session neither runs nor waits
    if (at.running || at.waiting || at.attention) return [];
    const sort = at.sessions.sort;
    return [["saved", "Saved sessions", at.history], ["chats", "Saved chats", at.chats]]
      .map(([key, title, all]) => {
        const folded = !sortFolded && !at.query && this.folded.has(key);
        const rows = folded ? matchingSaved(all, at) : savedSessions(all, { ...at, sort });
        return { key, title, rows };
      })
      .filter(({ rows }) => rows.length > 0);
  }

  savedSections(at, parts) {
    return parts.map(({ key: part, title, rows }) => {
      const key = at.query ? `found-${part}` : part; // what is found is not folded away as the rest is
      const open = !this.folded.has(key);
      return Stack.new()
        .spacing("xxs")
        .child(this.heading(key, title, rows.length))
        .children(open ? rows.slice(0, this.limit).map((s) => this.savedRow(at, s)) : [])
        .children(open ? this.showMore(key, rows.length) : []);
    });
  }

  sessionList(at) {
    const { sessions, attention, open, hidden, machines, host } = at;
    const shown = shownSessions(at);
    const narrowed = at.running || at.waiting || at.pinned || attention;
    const { groups, hosts } = sessionTree(shown, { ...at, sort: sessions.sort ?? "recent", grouped: this.grouped, current: sessions.current, narrowed });
    const saved = this.saved(at, false);
    const list = Stack.new().spacing("xs").inset("xs");
    if (shown.length === 0 && hosts.length === 0 && !(narrowed && saved.length > 0)) list.child(this.noSessions({ narrowed, online: sessions.open !== undefined, some: open.some((s) => !s.home), hidden }));
    else if (shown.length > 0) list.child(this.heading("sessions", "Sessions", shown.length));
    if (this.folded.has("sessions")) list.children(shown.filter(isWaiting).map((s) => this.sessionRow(at, s)));
    // with no other group beside it, "Sessions" says what "Active" would
    else if (groups.length === 1 && groups[0].key === "active") list.children(groups[0].rows.map((s) => this.sessionRow(at, s)));
    else list.children(groups.map((group) => this.section(at, group))).children(hosts.map((one) => this.machine(at, one)));
    if (at.enabled && !narrowed) {
      list.child(
        Button.new("machine-add").label("Add a machine…").icon("plus").size("sm").variant("ghost").disabled(!at.may("machine_add")).on_click(() => run("machine_add")),
      );
    }
    list.children(this.savedSections(at, saved));
    return ScrollArea.new("sessions").child(list);
  }

  noSessions({ narrowed, online, some, hidden }) {
    const start = Button.new("empty-new").label("New session").icon("plus").variant("primary").on_click(() => setUi({ new_menu_open: true }));
    const clear = Button.new("empty-clear").label("Clear filters").on_click((_, cx) => this.clearFilters(cx));
    const show = Button.new("empty-hidden").label("Show hidden").on_click(() => void send({ type: "set_filter", show_hidden: true }));
    if (!online) return this.empty("Waiting for Deckhand", "circle-alert", this.core.value || "The sessions come with its background core.", null);
    if (narrowed) return this.empty("No matching sessions", "search", "Nothing open or saved fits these filters.", clear);
    if (some && !hidden) return this.empty("Every session is hidden", "eye-off", "They run on. Show them to get back to them.", show);
    return this.empty("No open sessions", "terminal", "Start an agent in one of your projects.", start);
  }

  // ---- machines ----

  /** A machine, with what gets it on, and the sessions there. */
  machine(at, { machine, rows, groups }) {
    const { no, name, status } = machine;
    const key = `machine-${no}`;
    const [folded, online, request] = [this.folded.has(key), status === "online", machineCommand(machine)];
    const why = online ? "" : (this.linked.value ?? []).find((one) => one.no === no)?.why;
    const none = online && machine.hub_add_project && ![...at.places.values()].some(({ project, chats }) => !chats && project.machine === no);
    const line = Row.new()
      .spacing("xs")
      .inset("sm", "xs")
      .label(`${name}, ${machine.label || status}, ${rows.length}`)
      .on_click((_, cx) => this.fold(cx, key))
      .child(Icon.new(folded ? "chevron-right" : "chevron-down").size("sm").ink("muted"))
      .child(Text.new(name).size("sm").weight("medium").flex_1())
      .child(StatusPill.new(machineTone(machine), machine.label || status))
      .when(folded && rows.length > 0, (row) => row.child(Badge.new(String(rows.length))))
      .when(!!request, (row) => row.child(Button.new(`act-${key}`).label(machine.action).size("sm").disabled(!at.may(request.type)).on_click(inner(() => void send(request)))))
      .child(this.more(key, name, () => machineMenu(this, at, machine)));
    const under = folded
      ? rows.filter(isWaiting).map((s) => this.sessionRow(at, s, [name]))
      : groups.map((group) => this.section(at, group, [name]));
    return Stack.new()
      .spacing("xxs")
      .child(line)
      .when(!!why, (part) => part.child(Row.new().inset("lg", "none").child(Text.new(why).size("xs").ink("warning").wrap())))
      .child(Stack.new().pl(8).spacing("xxs").children(under))
      .when(!!none && !folded, (part) =>
        part.child(Button.new(`folder-${key}`).label(`Add folder on ${name}…`).icon("plus").size("sm").variant("ghost").disabled(!at.may("add_project")).on_click((_, cx) => addFolder(this, cx, machine))),
      );
  }

  // ---- projects ----

  /** `alone`: without what is under it, as a search has it. */
  projectRow(at, row, alone = false) {
    const { project, dock, name, sessions, needs } = row;
    const key = `project-${project.id}`;
    const [checkouts, open, selected] = [this.checkoutsOf(project), !alone && this.expanded.has(project.id), project.id === this.workspaces.value.selected];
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
      .child(this.more(key, name, () => projectMenu(this, at, project, name)));
    const line = Row.new()
      .spacing("xs")
      .inset("xs", "xs")
      .label(name)
      .selected(selected)
      .on_click((_, cx) => this.selectProject(cx, project))
      .when(!alone, (line) => line.child(IconButton.new(`expand-${key}`, open ? "chevron-down" : "chevron-right", open ? "Fold" : "Show sessions and checkouts").size("sm").on_click(inner((cx) => this.expand(cx, project)))))
      .child(Icon.new(dock ? "dry-dock" : "folder").ink(selected ? "accent" : "secondary"))
      .child(Stack.new().flex_1().min_w_0().child(first).child(second));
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
      return Row.new()
        .spacing("sm")
        .inset("sm", "xs")
        .label(`Open ${label} in the IDE`)
        .disabled(!!missing)
        .on_click(() => void send({ type: "open_workspace", path }))
        .child(Icon.new("folder-open").ink("muted"))
        .child(Text.new(label).flex_none())
        .child(quiet(missing ? "Missing" : path).flex_1())
        .child(this.more(`folder-${id}`, label, () => folderMenu(this, at, folder)));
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
      .children(rows.slice(0, this.limit).map((row) => this.projectRow(at, row)))
      .children(this.showMore("projects", rows.length))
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

  // ---- the search ----

  /** All that a search finds, open or not, in one list. */
  results(at) {
    const { sessions, query, attention, running, waiting, pinned } = at;
    const open = ranked(shownSessions(at), attention ? "attention" : (sessions.sort ?? "recent"));
    // a project neither runs nor waits
    const projects = running || waiting || attention ? [] : projectRows({ ...at, machine: "all", sort: this.workspaces.value.sort }).filter(({ project }) => !pinned || project.pinned);
    const saved = this.saved(at, false);
    const resumable = saved.flatMap(({ rows }) => rows).find((s) => !s.gone);
    this.first = open[0]
      ? () => this.focusSession(open[0])
      : projects[0]
        ? () => void send({ type: "select_project", project_id: projects[0].project.id })
        : resumable ? () => this.resume(resumable) : null;
    const list = Stack.new().spacing("xs").inset("xs");
    if (open.length > 0) list.child(this.section(at, { key: "found-open", title: "Open sessions", rows: open }));
    if (projects.length > 0) {
      const folded = this.folded.has("found-projects");
      list.child(
        Stack.new()
          .spacing("xxs")
          .child(this.heading("found-projects", "Projects", projects.length))
          .children(folded ? [] : projects.slice(0, this.limit).map((row) => this.projectRow(at, row, true)))
          .children(folded ? [] : this.showMore("projects", projects.length)),
      );
    }
    list.children(this.savedSections(at, saved));
    if (open.length + projects.length + saved.length === 0) {
      list.child(this.empty(`Nothing matches “${query}”`, "search", "No session, project or chat has these words.", Button.new("empty-clear").label("Clear filters").on_click((_, cx) => this.clearFilters(cx))));
    }
    return ScrollArea.new("results").child(list);
  }

  // ---- the frame ----

  /** What the list is narrowed to, in the words of the button that changes it. */
  filterLabel({ attention, running, waiting, pinned }) {
    const on = [attention && "Needs you", running && "Running", waiting && "Waiting", pinned && "Pinned"].filter(Boolean);
    return on.length > 1 ? `${on[0]} +${on.length - 1}` : (on[0] ?? "All");
  }

  header(at, tab) {
    const { needing, inbox, unread } = this.numbers.value;
    const agent = at.sessions.agent_name || "Atlas";
    const filter = this.filterLabel(at);
    const by = (tab === "projects" ? this.workspaces.value.sort : at.sessions.sort) ?? "recent";
    return Stack.new()
      .flex_none()
      .spacing("sm")
      .inset("sm")
      .child(
        Row.new()
          .spacing("xs")
          .child(Icon.new("deckhand").ink("accent"))
          .child(Text.new("Deckhand").weight("semibold").flex_1())
          .child(IconButton.new("bell", "bell", unread > 0 ? `Notifications, ${unread} unread` : "Notifications").on_click(() => run("notifications")))
          .when(unread > 0, (row) => row.child(Badge.new(short(unread)).tone("accent")))
          .child(IconButton.new("hide-bridge", "panel-left", "Hide Bridge").on_click(() => run("toggle_left"))),
      )
      .child(
        Row.new()
          .spacing("xs")
          .child(Button.new("new").label("New…").icon("plus").variant("primary").flex_1().on_click((_, cx) => this.openMenu(cx, newMenu(this, at))))
          .child(Button.new("atlas").label(agent).icon("bot").selected(this.homeOpen.value).flex_1().on_click(() => run("ask_agent")))
          .when(inbox > 0, (row) => row.child(Badge.new(short(inbox)).tone("accent")))
          .child(IconButton.new("palette", "search", "Quick switch, ⌘K").on_click(() => run("palette")))
          .child(IconButton.new("bridge-menu", "ellipsis", "Bridge actions").on_click((_, cx) => this.openMenu(cx, bridgeMenu()))),
      )
      .child(
        Row.new()
          .spacing("xs")
          .child(Stack.new().flex_1().min_w_0().child(SearchInput.new(this.search).label("Search sessions, projects and chats")))
          .child(
            Button.new("filter").label(filter).icon("settings-2").variant("ghost").selected(filter !== "All" || at.hidden).on_click((_, cx) => this.openMenu(cx, filterMenu(this, at, tab, by))),
          ),
      )
      .when(needing > 0, (header) =>
        header.child(
          Row.new()
            .spacing("xs")
            .inset("sm", "xs")
            .label(`${needYou(needing)}: open the Fleet`)
            .on_click(() => setUi({ fleet_open: true }))
            .child(Icon.new("circle-alert").size("sm").ink("warning"))
            .child(Text.new(`${needYou(needing)} →`).size("sm").weight("medium").ink("warning").flex_1())
            .child(Button.new("next-needing").label("Next").size("sm").variant("ghost").on_click(inner(() => void send({ type: "next_needing_you" })))),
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
      if (tab === "all_jobs") setUi({ jobs_open: true, jobs_pending: true, mods_open: false, atlas_open: false });
      else if (tab === "mods") setUi({ mods_open: true, mods_pending: true, jobs_open: false, atlas_open: false });
      else if (tab === "services") setUi({ jobs_open: false, mods_open: false });
      void send({ type: "set_left_tab", tab, keep_layout: true });
    };
    const docks = (this.workspaces.value.docks ?? []).length;
    const projects = projectCount(at.places, at.hidden);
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
        .child(Text.new(label).size("sm").flex_1())
        .when(!!mark, (row) => row.child(Icon.new("circle-alert").size("sm").ink(/** @type {any} */ (mark)[0])))
        .when(n > 0, (row) => row.child(fresh ? Badge.new(short(n)).tone("accent") : quiet(short(n))))
        .children(end);
    const add = IconButton.new("new-chat", "plus", "New chat").size("sm").disabled(!at.may("new_chat")).on_click(inner(newChat));
    return Stack.new()
      .flex_none()
      .inset("xs")
      .child(item("dry-dock", "info", "Dry Docks", docks, () => setUi({ dry_dock_open: true })))
      .child(item("folder", "accent", "Projects", projects, () => setUi({ projects_open: true })))
      .child(item("inbox", "link", "Chats", chats, () => setUi({ chats_open: true }), { end: [add] }))
      .child(item("folder-open", "secondary", "Open in IDE", 0, (cx) => this.openFolder(cx)))
      .child(item("calendar", "warning", "All jobs", jobs, page("all_jobs"), { on: left === "all_jobs", fresh: jobsUnread > 0 }))
      .child(item("palette", "info", "Mods", mods, page("mods"), { on: left === "mods", mark: modsNeed > 0 && ["warning", modsNeed === 1 ? "1 needs you" : `${modsNeed} need you`] }))
      .child(item("network", "success", "Services", running, page("services"), { on: left === "services", mark: failed > 0 && ["danger", `${failed} failed`] }))
      .child(item("chart-pie", "accent", "Usage", 0, () => run("usage_page")))
      .child(Divider.new())
      .child(item("settings", "muted", "Settings", 0, () => run("settings"), { end: [quiet("⌘,")] }));
  }

  /** The column while it is shut. */
  rail(at) {
    const { needing, inbox, unread } = this.numbers.value;
    const agent = at.sessions.agent_name || "Atlas";
    /** @type {(icon: string, label: string, go: (cx: any) => void, ink?: any, on?: boolean) => any} */
    const item = (icon, label, go, ink = "secondary", on = false) =>
      Tooltip.new(label).child(Row.new().justify("center").inset("sm").label(label).selected(on).on_click((_, cx) => go(cx)).child(Icon.new(icon).ink(ink)));
    return Stack.new()
      .flex_1()
      .spacing("xs")
      .inset("xs", "sm")
      .child(item("panel-left", "Show Bridge, ⌘B", () => run("toggle_left")))
      .child(item("plus", "New…", (cx) => this.openMenu(cx, newMenu(this, at)), "accent"))
      .child(item("bot", inbox > 0 ? `${agent}, ${inbox} for you` : agent, () => run("ask_agent"), inbox > 0 ? "accent" : "secondary", this.homeOpen.value))
      .child(item("search", "Quick switch, ⌘K", () => run("palette")))
      .child(item("folder", "Projects", () => setUi({ projects_open: true })))
      .child(item("layout-dashboard", needing > 0 ? `Fleet, ${needYou(needing)}` : "Fleet", () => setUi({ fleet_open: true }), needing > 0 ? "warning" : "secondary"))
      .child(Stack.new().flex_1())
      .child(item("bell", unread > 0 ? `Notifications, ${unread} unread` : "Notifications", () => run("notifications"), unread > 0 ? "accent" : "secondary"))
      .child(item("settings", "Settings, ⌘,", () => run("settings")));
  }

  bridge(at) {
    const tab = this.tab.value === "projects" ? "projects" : "sessions";
    return [this.header(at, tab), at.query ? this.results(at) : tab === "projects" ? this.projectList(at) : this.sessionList(at), Divider.new(), this.nav(at)];
  }

  render() {
    const at = this.read();
    this.first = null;
    return Panel.new()
      .w_full()
      .h_full()
      .children(this.open.value ? this.bridge(at) : [this.rail(at)])
      .child(CommandPalette.new(this.menu).on_run((id, cx) => this.choose(id, cx)))
      .child(this.prompt.draw())
      .child(this.info.draw(at.sessions.agent_name || "Atlas"));
  }
}
