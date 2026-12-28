// Settings: its pages in groups over the window, open while `ui.settings_open` is true or the core has its
// focus on `settings` or a part of it. Every change is a command of the core's; what is shown is what the core
// then says. Closed, it watches nothing but whether to open.
//
// The pages are in their own files. Here is what they share: the states of the controls, which are each
// made once and drawn in one place, one form and one question for all of them, and how a command is sent.

import { View, div } from "gpui-kit";
import {
  Badge, Checkbox, CodeEditor, CodeEditorState, ConfirmModal, FormModal, HighlightedText, InlineEditState, Input, InputState, ListDetailShell, OverlayState, Row, ScrollArea, Select, SelectState, Stack, Text,
} from "deckhand-ui";
import { command, setUi, store, toast, watch } from "deckhand";
import { RAIL, body, detail, frame, header, railRow, railTitle, split } from "../modals/chrome.js";
import { browseButton } from "../modals/folder.js";
import { alerts } from "./alerts.js";
import { appearance, layout, measured } from "./appearance.js";
import { atlas } from "./atlas.js";
import { editor } from "./editor.js";
import { harnesses } from "./harnesses.js";
import { instructions } from "./instructions.js";
import { gathered, library, libraryRail, locate, projectTools, spread } from "./library.js";
import {
  GROUPS, HARNESSES, LIMITS, PAGES, TABS, elsewhere, focused, index, isOpen, nameOf, placeFor, placeName, placeOf, search, targetOf, titled,
} from "./model.js";
import { button, sighted } from "./parts.js";
import { project } from "./project.js";
import { safety } from "./safety.js";
import { sessions } from "./sessions.js";
import { tools } from "./tools.js";
import { web } from "./web.js";

/** @typedef {import("deckhand").Command} Command */
/** @typedef {Record<string, string>} Values */
/** A field of a form. `folder`: its text is a folder of this Mac, which can be chosen too. Of `many`, several of `options` can be ticked: its value is theirs, a line to each. @typedef {{ key: string, label: string, hint?: string, value?: string, kind?: "text" | "choice" | "area" | "many", options?: string[][], optional?: boolean, folder?: boolean, when?: (values: Values) => boolean }} Field */
/** @typedef {{ title: string, description?: string, submit: string, fields: Field[], run: (values: Values) => Command | Command[], check?: (values: Values) => string, warn?: (values: Values) => string, then?: (data: any, cx: any) => void }} Form */
/** @typedef {{ title: string, message: string, label: string, command: Command | Command[], check?: () => string, then?: (data: any, cx: any) => void }} Question */

/** @type {Record<string, (v: any) => any[]>} */
const DRAW = { appearance, layout, sessions, editor, alerts, harnesses, instructions, tools, project, atlas, safety, web };
/** The pages with a bar of their own, over a list that is about one thing. @type {Record<string, (v: any) => any>} */
const WHOLE = { library, project_tools: projectTools };
const SCOPE = {
  appearance: "Global · All projects on this Mac",
  layout: "Global · All projects on this Mac",
  sessions: "Global · All projects on this Mac",
  editor: "Global · All editors on this Mac",
  alerts: "Global · This Mac",
  harnesses: "Global defaults · Projects can override them",
  instructions: "Global instructions and project files",
  tools: "",
  project: "",
  atlas: "Global · All projects on this Mac",
  safety: "Global · Only you can change these settings, never an agent.",
  web: "Global · Connections to and from this Mac",
};

/** What there are notifications of, and when macOS shows one. */
const NOTICES = ["finished", "waiting", "errors", "jobs"];
const DELIVERY = [["never", "Never"], ["background", "In background"], ["always", "Always"]];
const WIDTHS = [240, 280, 320, 400, 480, 560];
const RETENTION = [30, 90, 365, 0];

/** `[value, label]` rows, with the value that is set when they do not have it. */
const withValue = (options, value, label = titled) => (value === "" || options.some(([own]) => own === value) ? options : [...options, [value, label(value)]]);

const settingOf = (s, id) => s.settings?.items?.find((item) => item.id === id);
const noticeOf = (s, kind) => s.settings?.notifications?.find((one) => one.kind === kind);
const daysOf = (s) => String(s.settings?.memory_fts_retention ?? "");
const widthOf = (s) => String(Math.round(s.status?.right_width ?? 0) || "");
const modelOf = (s) => settingOf(s, "atlas_model")?.value ?? "";

/** The dropdowns that show a value of the core's: which page draws it, which value it is, and what it offers. @type {Record<string, [string, (s: any) => string, (s: any) => string[][]]>} */
const DROPDOWNS = {
  width: ["layout", widthOf, (s) => withValue(WIDTHS.map((width) => [String(width), `${width} px`]), widthOf(s), (width) => `${width} px`)],
  model: ["atlas", modelOf, (s) => withValue([["", "pi's own default"], ...(s.settings?.choices?.models ?? []).map((model) => [model.id, model.id])], modelOf(s), String)],
  retention: ["atlas", daysOf, (s) => withValue(RETENTION.map((days) => [String(days), days ? `${days} days` : "Unlimited"]), daysOf(s), (days) => `${days} days`)],
  ...Object.fromEntries(
    NOTICES.flatMap((kind) => [
      [`sound_${kind}`, ["alerts", (s) => noticeOf(s, kind)?.sound ?? "", (s) => (s.settings?.choices?.sound ?? ["none"]).map((sound) => [sound, titled(sound)])]],
      [`os_${kind}`, ["alerts", (s) => noticeOf(s, kind)?.os ?? "", () => DELIVERY]],
    ]),
  ),
};

/** The values that are edited in place: which page draws it, its label, and what it is now. @type {Record<string, [string, string, (s: any) => any]>} */
const EDITS = {
  agent_name: ["atlas", "Atlas's name", (s) => s.settings?.agent_name],
  pi_path: ["atlas", "pi for jobs", (s) => s.settings?.pi_path],
  web_listen: ["web", "Address", (s) => s.settings?.web_listen],
  ...Object.fromEntries(Object.entries(LIMITS).map(([id, [label]]) => [id, ["atlas", label, (s) => s.settings?.job_limits?.[id]]])),
};

const LIBRARY = { value: "0", label: "Every project" };
const NO_PROJECT = { value: "0", label: "Choose a project…" };
/** What a list of tools can be cut down to. */
const FILTERS = [["all", "All"], ["library", "Library"], ["local", "Project only"], ["review", "Needs review"], ["archived", "Archived"]];
/** An icon for each part of the page about the tools themselves (`TABS.tools`). */
const TOOL_ICONS = ["book-open", "network", "blocks", "bot", "package", "copy"];
/** How long a title may be on the button that leads back to it. */
const RETURN_MAX = 28;
/** What only reads or shows something: nothing that Undo would be asked for. (`apply` writes what it planned.) */
const LOOKS = ["atlas_overview", "copy_control_token", "instruction_plan", "open_file", "open_workspace", "rescan", "reveal_in_finder", "setup_sheet", "skill_verify", "update_check"];
const looks = (/** @type {{ type: string, apply?: unknown }} */ { type, apply }) => LOOKS.includes(type) && !apply;
const SECOND = 1000;

/** The fields of a form that only a view of this has: the ones ticked. As the kit's states, but its own. */
const manyState = (heard) => {
  let own = "";
  return { value: () => own, set_value: (value) => ((own = value), heard()) };
};

/** What the button that closes Settings goes back to: the session on screen, or its project. */
function origin(s) {
  const session = s.sessions?.open?.find((one) => one.id === s.sessions.current);
  const name = session ? session.title || nameOf(s.workspaces?.items?.find((one) => one.id === session.project)) : nameOf(s.tools?.project);
  return name.length > RETURN_MAX ? `${name.slice(0, RETURN_MAX - 1).trimEnd()}…` : name;
}

export default class Settings extends View {
  init(_, cx) {
    this.cx = cx; // for what comes later than a handler: a timer
    // the overlays: the page itself, and over it one form and one question, for whoever needs them
    this.shell = OverlayState.new("modal");
    this.dialog = OverlayState.new("modal");
    this.sure = OverlayState.new("modal");
    this.up = false;
    // What was asked for goes by the number it was asked under: what comes after a newer one is dropped.
    this.openGen = 0; // of the page's openings and closings
    this.formGen = 0; // of the form's, and of what is read for one
    /** @type {Record<string, number>} */
    this.readGen = {}; // of each command that reads
    this.pointGen = 0; // of where the core is told to have its focus
    /** @type {string | undefined} */
    this.pointed = undefined; // where it was told to, until it answers
    this.turning = false; // whether that is for a page the window asked for: what the core points at before it answers was pressed before
    this.priorFocus = ""; // the core's focus when Settings opened, so early Escape still cancels in-flight set_focus("settings")

    // drawn again when any of these changes, while it is open: closed they are all null
    const shown = (select) => watch((s) => (isOpen(s) || this.shell.is_open() ? select(s) : null));
    this.opened = watch(isOpen);
    this.reads = 0;
    this.seen = watch(() => this.reads);
    this.settings = shown((s) => s.settings);
    this.status = shown((s) => s.status);
    /** How the editors are, as the window keeps it. */
    this.editor = shown((s) => s.ui?.editor);
    this.projects = shown((s) => s.workspaces?.items);
    this.selected = shown((s) => s.workspaces?.selected);
    /** The project the core has its focus on, that of the session on screen: the sidebar may have another one selected. */
    this.focusProject = shown((s) => s.tools?.project);
    this.mods = shown((s) => s.atlas?.mods);
    this.log = shown((s) => s.atlas?.log);
    this.setups = shown((s) => s.tools?.templates);
    this.files = shown((s) => s.tools?.project_files);
    this.plans = shown((s) => s.tools?.plans);
    /** The session on screen; 0 for none. */
    this.session = shown((s) => s.sessions?.current);
    this.origin = shown(origin);

    this.compact = false;
    this.page = PAGES[0][0];
    this.search = InputState.new("Search settings");
    this.search.on("change", (_, cx) => cx.notify());
    this.search.on("submit", (_, cx) => this.jump(cx));
    /** The project chosen in the list of Project Settings, or of a project's tools; 0 is the one on screen. */
    this.picked = 0;
    this.projectSearch = InputState.new("Find a project");
    this.projectSearch.on("change", (_, cx) => cx.notify());
    this.sought = ""; // the setting that is marked, for a search or a link led to it
    this.visits = 0; // a page that is gone to is shown from its top
    this.harness = ""; // of Harnesses, or "rules"
    /** The tab of each page that has some. @type {Record<string, number>} */
    this.tabs = {};
    this.unfolded = ""; // the one thing that shows its details
    /** The code shown to pair a browser, `{ code, address, ends, known }`, or `{ over }`: why it is gone. */
    this.pairing = null;
    this.clock = undefined; // counts it down
    /** The core's own state, for what no view has: folders, and where accounts are. */
    this.core = null;
    this.formerHome = ""; // the main folder before the one chosen here
    this.finder = InputState.new("Find a tool");
    this.finder.on("change", (_, cx) => this.sift(cx));
    /** How many of each long list are shown, once more of it was asked for (`paged`). @type {Record<string, number>} */
    this.pages = {};
    this.by = "tool"; // how the Tool Library is looked through: a tool's places, or a place's tools
    this.kind = 0; // of its tools (`KINDS`)
    this.folded = false; // whether that kind's list is folded away, to get to the next
    this.chosen = ""; // the tool that is shown in it; "" is the first of its kind
    this.placed = 0; // the place that is shown in it; 0 is what every project starts with
    /** The tools in the places that have choices of their own, as last read (`compared` in library.js). */
    this.compared = null;
    /** What one tool is in the others, where the library's answer is not theirs: `{ tool, in, left }`, by their ids, and how many are still to be read. */
    this.apart = null;
    this.apartGen = 0;
    this.fresh = false; // whether the tools were compared since the last change
    this.lastChange = 0; // the change that Undo takes back: the last thing that was done here, 0 when that is in no history
    this.sending = 0; // how many changes the core has not answered
    this.verified = null;
    this.verifyGen = 0; // of what a skill is checked for
    this.checked = "";
    /** How fast the window draws, as it was last looked up; `null` where nothing measures it. */
    this.perf = null;
    /** The catalog as it was last read, its tools by their ids, and the project it is of. */
    this.listed = { project: -1, catalog: null, ...gathered(null) };
    /** What an agent gets as instructions, as it was last read: `{ harness, id, name, plan }`, `id` and `name` the project's. */
    this.planned = null;
    this.planGen = 0; // of what is read for it
    this.planFor = 0; // the project it is read for
    this.backups = null;
    this.access = null;
    this.granting = null;
    this.caller = "control";

    // empty until it opens, and then as the core has them (`sync`)
    this.selects = Object.fromEntries(Object.keys(DROPDOWNS).map((key) => [key, SelectState.new([], [])]));
    this.scope = SelectState.new([LIBRARY.value], [LIBRARY.label], LIBRARY.value);
    this.grantAgent = SelectState.new(Object.keys(HARNESSES), Object.values(HARNESSES).map(({ name }) => name), "pi");
    this.grantee = SelectState.new([NO_PROJECT.value], [NO_PROJECT.label], NO_PROJECT.value);
    this.filters = {
      state: SelectState.new(FILTERS.map(([id]) => id), FILTERS.map(([, label]) => label), "all"),
      harness: SelectState.new(["", ...Object.keys(HARNESSES)], ["Every harness", ...Object.values(HARNESSES).map(({ name }) => name)], ""),
    };
    this.edits = Object.fromEntries(Object.entries(EDITS).map(([key, [, label]]) => [key, InlineEditState.new(label, "")]));
    /** @type {Record<string, string>} */
    this.synced = {};
    /** @type {any} */
    this.form = null;
    /** @type {Question} */
    this.question = null;
    this.problem = "";
    this.busy = false;
    this.fields = {
      text: Array.from({ length: 8 }, () => InputState.new()),
      choice: Array.from({ length: 5 }, () => SelectState.new([], [])),
      area: [CodeEditorState.new("markdown")],
    };
    for (const state of [...this.fields.text, ...this.fields.area]) state.on("change", (_, cx) => this.typed(cx));

    // A subscription to the store itself would outlive a reload of this file; a `watch` goes with the view.
    // The last of them, so that the others have their values by the time it opens anything.
    this.place = placeOf({});
    watch((s) => this.follow(s));
  }

  // ---- what the pages read ----

  /** The core's settings, before it sent them too. */
  get s() {
    return this.settings.value ?? {};
  }

  /** The tools may be changed: this window is the user's, on this Mac. */
  get manages() {
    return this.s.can_manage_tools === true;
  }

  /** A setting as the core's registry describes it. */
  item(id) {
    return this.s.items?.find((item) => item.id === id) ?? {};
  }

  /** Whether the last thing that was done here can be taken back. The core offers the last one of its history, whatever was done after it. */
  get undoable() {
    return this.lastChange > 0 && this.s.undo?.change_id === this.lastChange;
  }

  /** The tab of the page that is shown. */
  get tab() {
    return this.tabs[this.page] ?? 0;
  }

  set tab(tab) {
    this.tabs = { ...this.tabs, [this.page]: tab };
  }

  /** MCP servers, extensions and plugins, and mods are the same in every project. */
  get globalTools() {
    return this.page === "tools" && [1, 2, 4].includes(this.tab);
  }

  /** The project the tools are shown for, listed, made, copied and checked in; 0 is the library. */
  get project() {
    if (this.page === "library") return this.by === "place" ? this.placed : 0;
    return this.ofProject ? this.planTarget.id : Number(this.scope.value() || 0);
  }

  /** Whether the page is about one project. */
  get ofProject() {
    return this.page === "project" || this.page === "project_tools";
  }

  /** That project as it is now: `{ id, name, cwd }`, or nothing for the library. */
  get scoped() {
    return this.projectOf(this.project);
  }

  projectOf(id) {
    const found = id ? this.localProjects().find((project) => project.id === id) : undefined;
    return found && { id, name: nameOf(found), cwd: found.cwd ?? "" };
  }

  /** What was last read of the tools; `null` while that is another project's. */
  get catalog() {
    return this.listed.project === this.project ? this.listed.catalog : null;
  }

  /** The project a page is about: the one chosen in Project Settings, else the one on screen. Its id is 0 when there is none. */
  get planTarget() {
    const chosen = this.page === "project_tools" ? this.placeAt(this.picked) : this.page === "project" && this.projectOf(this.picked);
    return chosen ? { id: chosen.id, name: chosen.name, workspace: chosen.cwd } : this.current;
  }

  /** The project on screen: of its files and its memory the core tells, of another one's it does not. */
  get current() {
    const { id = 0, label = "", workspace = "" } = this.focusProject.value ?? {};
    return { id, name: label, workspace };
  }

  /** A tool of the catalog, as it was last read. */
  tool(id) {
    return this.byId.get(id);
  }

  /** The tools of the catalog by their ids; none while it is another project's. @returns {Map<string, any>} */
  get byId() {
    return this.catalog ? this.listed.byId : new Map();
  }

  /** The tools of a kind, by their names. @returns {any[]} */
  ofKind(kind) {
    return (this.catalog && this.listed.kinds.get(kind)) || [];
  }

  localProjects(items = this.projects.value) {
    return (items ?? []).filter((project) => project.id && !project.machine && !project.missing && project.group !== "chats");
  }

  /** Where tools are on or off: Chats, and the projects of this Mac. `aside`: a hidden one that has no choices of its own and is not on screen. */
  allPlaces() {
    const { id: here } = this.current;
    const chats = (this.projects.value ?? []).filter((one) => one.id && one.group === "chats" && !one.machine && !one.missing).map((one) => ({ id: one.id, name: "Chats", cwd: one.cwd ?? "", icon: "message-circle", aside: false }));
    const projects = this.localProjects()
      .map((one) => ({ id: one.id, name: nameOf(one), cwd: one.cwd ?? "", icon: one.kind === "dry_dock" ? "dry-dock" : "folder", aside: Boolean(one.hidden || one.tidied) && one.id !== here && !this.compared?.at.has(one.cwd) }))
      .toSorted((a, b) => a.name.localeCompare(b.name));
    return [...chats, ...projects];
  }

  /** Those the library lists. */
  places() {
    return this.allPlaces().filter(({ aside }) => !aside);
  }

  placeAt(id) {
    return id ? this.allPlaces().find((place) => place.id === id) : undefined;
  }

  // ---- open and closed ----

  /**
   * Opens and closes it with the store. It runs for each change, in a selector: it must not change the store
   * itself, or the watches after it would hear of the changes in the wrong order.
   */
  follow(s) {
    const [was, now] = [this.place, placeOf(s)];
    const turned = now.turned !== "" && now.turned !== was.turned;
    const asked = turned || (now.asked && !was.asked);
    if (turned) Promise.resolve().then(() => setUi({ settings_page: null })); // so that it can be asked for again
    if (now.focused && !asked && this.pointed === "") return this.up ? this.where : ""; // it was closed here, and the core has yet to hear
    if (now.focused) {
      this.priorFocus = "";
      if (s.ui?.settings_pending === true) Promise.resolve().then(() => setUi({ settings_pending: null }));
    }
    this.place = now;
    if (asked) this.enter(s, now.turned);
    else if (now.focused && (now.widget !== was.widget || now.target !== was.target)) this.turning || this.enter(s);
    else if (this.up && elsewhere(was, now, this.pointed === "settings")) this.drop();
    if (!this.up) return "";
    if (now.settings !== was.settings || now.status !== was.status) this.sync(s);
    if (now.projects !== was.projects) {
      const { project } = this;
      this.offerScopes(s);
      if (this.placed && !this.placeAt(this.placed)) this.placed = 0;
      if (project !== this.project) {
        this.pages = {};
        this.refresh(); // it is gone: the library's are shown
      } else if (this.page === "library" && this.apart?.left === 0) void locate(this, false);
    }
    if (this.planFor !== this.planTarget.id) {
      Object.assign(this, { planFor: this.planTarget.id, planned: null, planGen: this.planGen + 1, pages: {} });
      if (this.ofProject) this.refresh();
    }
    if (this.pairing?.code) this.paired();
    return this.where;
  }

  /** What is shown, for the watch that draws it again. */
  get where() {
    return [this.page, this.harness, this.tab, this.sought, this.visits].join(":");
  }

  /** Opens it, or goes to what the core points at now, or to the page the window asked for (`turned`). */
  enter(s, turned = "") {
    const [now, opens, was] = [placeOf(s), !this.up, this.where];
    this.visit(turned || targetOf(s));
    if (opens) {
      this.up = true;
      this.openGen += 1;
      this.planFor = this.planTarget.id;
      this.priorFocus = s.navigation?.focus_widget ? `${s.navigation.focus_widget}:${s.navigation.focus_target ?? ""}` : "";
      this.sync(s, true);
      this.offerScopes(s);
      this.shell.open();
      if (!["project", "project_tools", "library", "tools"].includes(this.page)) this.search.focus(); // (these have a list of their own: list())
    } else if (was !== this.where) {
      this.sync(s);
    }
    // the core gathers what the pages show (models, skills, plugins, subagents) only while it has its focus here
    if (turned) this.point("settings", true);
    else if (now.widget === "shortcuts" || (opens && (this.pointed ?? (focused(s) ? "settings" : "")) === "")) this.point("settings");
    if (opens || was !== this.where) this.refresh();
  }

  /**
   * Closes it whatever is typed in it: the window goes elsewhere, and no question about it may stay over that.
   * Each of its layers goes by itself: what the window went to may be open over them already, and stays.
   */
  drop() {
    if (!this.ended()) return;
    for (const edit of Object.values(this.edits)) edit.cancel();
    for (const overlay of [this.dialog, this.sure, this.shell]) overlay.dismiss();
    const { openGen } = this;
    Promise.resolve().then(() => openGen === this.openGen && this.closed()); // not from within a selector
  }

  /** Nothing asked for before now is wanted any more. False when it was closed already. */
  ended() {
    if (!this.up) return false;
    this.up = false;
    this.openGen += 1;
    this.formGen += 1;
    return true;
  }

  /** It is closed: say so to whoever had it open. */
  closed() {
    this.ended();
    this.clock?.cancel();
    Object.assign(this, { pairing: null, clock: undefined, granting: null, planned: null, unfolded: "", sought: "", compared: null, fresh: false, apart: null, by: "tool", kind: 0, folded: false, chosen: "", placed: 0, form: null, question: null, pages: {}, picked: 0 });
    this.search.set_value("");
    this.projectSearch.set_value("");
    this.finder.set_value("");
    const now = store.getState();
    const pending = now.ui?.settings_pending === true;
    if (now.ui?.settings_open || pending) setUi({ settings_open: false, settings_page: null, ...(pending ? { settings_pending: null } : {}) });
    const nowFocus = now.navigation?.focus_widget ? `${now.navigation.focus_widget}:${now.navigation.focus_target ?? ""}` : "";
    const otherFocus = Boolean(nowFocus) && !focused(now) && nowFocus !== this.priorFocus;
    if (!otherFocus && ((this.pointed ?? (focused(now) ? "settings" : "")) !== "" || pending)) this.point("");
    else if (otherFocus && this.pointed === "settings") this.pointed = undefined;
    this.priorFocus = "";
  }

  /**
   * Tells the core to have its focus on Settings, or on nothing. Its answer comes after the change it made. The core
   * does what it is told in turn: while it has not answered for a page the window asked for (`turning`), what it
   * points at was asked for before that; what it points at by then was asked for after it.
   */
  async point(widget, turning = false) {
    const own = (this.pointGen += 1);
    Object.assign(this, { pointed: widget, turning });
    const result = await command({ type: "set_focus", widget });
    if (own === this.pointGen) {
      Object.assign(this, { pointed: undefined, turning: false });
      const s = store.getState();
      if (turning && this.up && targetOf(s)) {
        this.enter(s);
        setUi({});
      } else if (widget === "" && focused(s)) setUi({}); // it is asked for again already, which follow() took for the old focus
    }
    if (!result.ok) toast(result.error || "The core refused it", "danger");
  }

  /** For what is done elsewhere in the window: closed first, so that what comes next has the focus. */
  leave() {
    if (!this.up) return;
    this.drop();
    this.closed();
  }

  /** Goes to the page and the tab of a setting, and marks it. */
  visit(target) {
    const place = placeFor(target);
    if (!place) return;
    const { page, tab } = place;
    // the way to a project's settings is by its files, which nobody looked for: the page is shown from its top
    Object.assign(this, { page, sought: ["project_files", "library", "project_tools"].includes(target) ? "" : target, unfolded: "", pages: {}, visits: this.visits + 1, picked: 0 });
    if (page === "harnesses" && tab) this.harness = String(tab);
    else if (tab !== undefined) this.tab = tab;
    else if (page === "project_tools") this.tab = 0;
    if (page === "library") this.by = "tool";
  }

  /** Goes to what a search found. */
  go(cx, { id, place }) {
    this.visit(place.split(".")[0]);
    const { page, tab } = this.partsOf(place);
    if (page === "harnesses") this.harness = tab || this.harness;
    else if (tab) this.tab = Number(tab);
    if (id === "tools-policy") Object.assign(this, { by: "place", placed: 0 });
    this.sought = id;
    const s = store.getState();
    this.sync(s);
    if (this.page === "tools" || this.page === "safety") this.offerScopes(s);
    this.refresh();
    cx.notify();
  }

  partsOf(place) {
    const [page, tab = ""] = place.split(".");
    return { page, tab };
  }

  show(page, cx) {
    Object.assign(this, { page, unfolded: "", sought: "", pages: {}, visits: this.visits + 1 });
    const s = store.getState();
    this.sync(s);
    if (page === "tools" || page === "safety") this.offerScopes(s);
    this.refresh();
    cx.notify();
  }

  /** Shows the settings of another project, or its tools. */
  pickProject(id, cx, page = "project") {
    Object.assign(this, { picked: id, page });
    Object.assign(this, { planFor: this.planTarget.id, planned: null, planGen: this.planGen + 1 });
    this.show(page, cx);
  }

  /** Shows another part of the page. */
  turn(cx, part) {
    Object.assign(this, { ...part, unfolded: "", sought: "", pages: {}, verified: null, visits: this.visits + 1 });
    this.refresh();
    cx.notify();
  }

  set(cx, fields) {
    Object.assign(this, fields);
    cx.notify();
  }

  /** What a list is cut down to has changed: it is shown from its start again. */
  sift(cx) {
    this.set(cx, { pages: {} });
    if (this.page === "library") void locate(this);
  }

  /** Shows the details of one thing, or hides them. */
  unfold(id, cx) {
    this.set(cx, { unfolded: this.unfolded === id ? "" : id, verified: null });
  }

  // ---- commands ----

  /**
   * Sends a command and says why when it is refused. What the core asks the user first is asked by the
   * window itself: a control then goes back to what is set until the answer. When Settings was closed before
   * the answer, nothing comes of it but the reason of a refusal.
   * @param {Command | Command[]} requests one, or some to do in turn until one is refused
   * @param {(data: any, cx: any) => void} [then]
   * @param {(error: string, cx: any) => boolean} [refused] whether it did something about a refusal: then it is not said
   * @param {boolean} [reads] whether it only reads something
   */
  do(cx, requests, then, refused, reads) {
    const { openGen } = this;
    this.fresh = false; // the tools are read again after this, and what is still to come of them is from before it
    this.readGen.catalog_list = (this.readGen.catalog_list ?? 0) + 1;
    cx.spawn(async (cx) => {
      const result = await this.send(cx, [requests].flat(), reads);
      const here = openGen === this.openGen && this.up && this.shell.is_open();
      const dealt = !result.ok && here && refused?.(result.error ?? "", cx);
      if (!result.ok && !result.needs_confirmation && !dealt) toast(result.error || "The core refused it", "danger");
      if (!here) return;
      if (result.ok) then?.(result.data ?? {}, cx);
      else {
        this.synced = {};
        this.sync(store.getState(), true);
      }
      this.refresh();
      cx.notify();
    });
  }

  /**
   * Reads what a form starts from, then lets `ask` open it: unless Settings was closed by then, or another
   * form was asked for.
   * @param {Command} request
   * @param {(data: any, cx: any) => void} ask
   */
  load(cx, request, ask) {
    const own = (this.formGen += 1);
    this.do(cx, request, (data, cx) => own === this.formGen && ask(data, cx), undefined, true);
  }

  /**
   * Sends some commands in turn until one is refused, and has Undo be of the last change among them. One that is in
   * no history, or that the user is asked about first, leaves nothing to undo: what there is was done before it.
   * @param {Command[]} requests
   */
  async send(cx, requests, reads = false) {
    const changes = !reads && !requests.every((request) => looks(request));
    this.sending += Number(changes);
    let result;
    for (const request of requests) {
      result = await command(request);
      if (!reads && !looks(request) && (result.ok || result.needs_confirmation)) this.lastChange = result.data?.sync_change_id || result.data?.change_id || 0;
      if (!result.ok) break;
    }
    this.sending -= Number(changes);
    cx.notify();
    return result;
  }

  /**
   * Changes a tool in all of its places: they are all read again first, and nothing is sent unless it is still what
   * was on screen. What is said then is that nothing was done.
   * @param {() => Command | undefined} plan what to send, by what is known then; nothing when that is not enough
   */
  sweep(cx, plan) {
    const asked = plan();
    if (!asked) return;
    const { openGen } = this;
    const reading = this.refresh();
    cx.notify();
    cx.spawn(async (cx) => {
      await reading;
      const now = openGen === this.openGen ? plan() : undefined;
      if (JSON.stringify(now) === JSON.stringify(asked)) return this.do(cx, now);
      toast("Nothing was changed: where it is on is not as it was shown, or could not be read. Look again.", "warning");
    });
  }

  /** Puts what the core has in the controls of the page on screen: in those it changed for, or in all of them. */
  sync(s, all = false) {
    const moved = (key, value) => this.synced[key] !== value && ((this.synced[key] = value), true);
    for (const [key, [page, value, options]] of Object.entries(DROPDOWNS)) {
      if (page !== this.page) continue;
      const [state, own, offered] = [this.selects[key], value(s), options(s)];
      const others = moved(`${key} options`, JSON.stringify(offered));
      if (others) state.set_options(offered.map(([value, label]) => ({ value, label })));
      if (moved(key, own) || others || all) state.set_value(own);
    }
    for (const [key, [page, , value]] of Object.entries(EDITS)) {
      if (page !== this.page) continue;
      const own = String(value(s) ?? "");
      if (moved(key, own) || all) this.edits[key].set_value(own);
    }
  }

  /** Reads again what the store does not have, for the page that shows it. What it gives back ends when the tools are read. */
  refresh() {
    if (!this.shell.is_open()) return;
    const { page, project } = this;
    let tools;
    if (page === "tools" || page === "library" || this.ofProject) {
      this.fresh = false;
      tools = this.read({ type: "catalog_list", project_id: project, ...(page === "library" && { compare: true }) }, (catalog) => {
        this.listed = { project, catalog, ...gathered(catalog) };
        if (page !== "library") return;
        if (catalog?.compare) Object.assign(this, { compared: spread(catalog.compare), fresh: true });
        return locate(this);
      });
    }
    if (page === "tools" && this.manages) this.read({ type: "adoption_list" }, (backups) => (this.backups = backups));
    if (page === "safety") this.read({ type: "grant_list" }, (access) => (this.access = access));
    if (page === "sessions" || page === "harnesses") this.read({ type: "get_state" }, (state) => (this.core = state));
    if (page === "layout") this.perf = measured();
    return tools;
  }

  /**
   * Reads what one tool is in some places, each asked for by itself: the comparison has only those with choices of
   * their own, and to the others the library's answer does not apply. One after the other, until another is asked for.
   * What was known stays until it is read again; what the core refuses to tell is not known (`unread`). A place that
   * came meanwhile is asked about after them.
   */
  async readApart(tool, kind, places) {
    const own = (this.apartGen += 1);
    const found = new Map(this.apart?.tool === tool ? this.apart.in : []);
    const apart = (this.apart = { tool, in: found, left: places.length });
    const keep = (id, data) => {
      const there = data?.tools?.find(({ resolution }) => resolution.id === tool)?.resolution;
      found.set(id, there ?? (data?.tools ? { on: false, source: "missing" } : { on: undefined, source: "unread" }));
      apart.left -= 1;
    };
    for (const { id } of places) {
      if (own !== this.apartGen || !this.up) return;
      await this.read({ type: "catalog_list", project_id: id, kind }, (data) => own === this.apartGen && keep(id, data), "apart");
    }
    if (own === this.apartGen && this.up) await locate(this, false);
  }

  /**
   * What is read when it opens is asked for in a selector, which has no `cx` to notify. The number of reads is
   * watched instead, and the store told to look. An answer is kept if it is the last that was asked for. It ends when
   * what `keep` goes on with has.
   * @param {Command} request
   * @param {(data: any) => void} keep
   * @param {string} [as] what it is read for, when one command is for several
   */
  async read(request, keep, as) {
    as ??= request.type;
    const own = (this.readGen[as] = (this.readGen[as] ?? 0) + 1);
    const { openGen } = this;
    const result = await command(request);
    if (own !== this.readGen[as] || openGen !== this.openGen || !this.shell.is_open()) return;
    const kept = keep(result.ok ? result.data : { error: result.error || "The core did not answer" });
    this.reads += 1;
    setUi({});
    await kept;
  }

  offerScopes(s) {
    const projects = this.localProjects(s.workspaces?.items).map((project) => ({ value: String(project.id), label: nameOf(project) }));
    for (const { state, none } of [{ state: this.scope, none: LIBRARY }, { state: this.grantee, none: NO_PROJECT }]) {
      const options = [none, ...projects];
      const chosen = state.value();
      state.set_options(options);
      state.set_value(options.some(({ value }) => value === chosen) ? chosen : none.value); // one that is gone is nobody's any more
    }
  }

  // ---- a code to pair a browser with ----

  /** Shows a code for as long as the core takes it. */
  pair(cx, { code, address, expires_in = 0 }) {
    this.set(cx, { pairing: { code, address, ends: Date.now() + expires_in * SECOND, known: (this.s.web?.devices ?? []).map(({ id }) => id) } });
    this.tick();
  }

  /** What is left of it, in whole seconds. */
  get left() {
    return Math.max(0, Math.ceil(((this.pairing?.ends ?? 0) - Date.now()) / SECOND));
  }

  tick() {
    this.clock?.cancel();
    this.clock = undefined;
    if (!this.pairing?.code) return;
    if (this.left === 0) this.pairing = { over: "The code has expired. Show a new one." };
    else this.clock = this.cx.timer.after(SECOND, () => this.tick());
    this.cx.notify();
  }

  /** Drops the code once it was used, or web access is off: nobody can pair with it then. */
  paired() {
    const { enabled, listening, devices = [] } = this.s.web ?? {};
    const added = devices.find(({ id }) => !this.pairing.known.includes(id));
    if (added) this.pairing = { over: `${added.name || "A browser"} is paired. The code cannot be used again.` };
    else if (enabled === false || listening === false) this.pairing = { over: "Web access is off, so the code no longer works." };
  }

  // ---- the form and the question ----

  /** @param {Form} form */
  ask(cx, form) {
    if (!this.shell.is_open()) return; // it would be over the window, with nothing drawn to close it by
    this.formGen += 1;
    const free = { text: [...this.fields.text], choice: [...this.fields.choice], area: [...this.fields.area] };
    const fields = form.fields.map((field) => ({ value: "", kind: "text", ...field, state: field.kind === "many" ? manyState(() => this.typed(this.cx)) : free[field.kind ?? "text"].shift() }));
    Object.assign(this, { form: { ...form, fields }, problem: "", busy: false });
    for (const { kind, options, state, value } of fields) {
      if (kind === "choice") /** @type {any} */ (state).set_options(options.map(([own, label]) => ({ value: own, label })));
      state.set_value(value);
    }
    this.dialog.set_dirty(false);
    this.dialog.open();
    cx.notify();
  }

  typed(cx) {
    if (!this.form) return;
    this.dialog.set_dirty(this.changed());
    this.problem = "";
    cx.notify();
  }

  changed() {
    return this.form.fields.some(({ state, value }) => (state.value() ?? "") !== value);
  }

  values() {
    return Object.fromEntries(this.form.fields.map(({ key, kind, state }) => [key, kind === "area" ? state.value() : (state.value() ?? "").trim()]));
  }

  /** The fields there are for what is chosen in the others. */
  asked() {
    const values = this.values();
    return this.form.fields.filter(({ when }) => !when || when(values));
  }

  /** Why the form cannot be sent as it is; "" when it can. */
  missing() {
    const values = this.values();
    const empty = this.asked().find(({ key, optional }) => !optional && !values[key]);
    return empty ? (empty.kind === "many" ? `${empty.label}: tick one or more.` : `${empty.label} is needed.`) : (this.form.check?.(values) ?? "");
  }

  submit(cx) {
    const form = this.form;
    if (!form || this.busy || this.missing()) return;
    const requests = [form.run(this.values())].flat();
    this.set(cx, { busy: true, problem: "" });
    cx.spawn(async (cx) => {
      const result = await this.send(cx, requests);
      if (this.form !== form) return;
      this.busy = false;
      // what the core asks the user first is out of this form's hands
      if (!result || result.ok || result.needs_confirmation) {
        this.dialog.commit();
        if (result?.ok) form.then?.(result.data ?? {}, cx);
        this.refresh();
      } else this.problem = result.error || "The core refused it";
      cx.notify();
    });
  }

  /** Asks before what cannot be taken back. Not for what the core asks about itself. @param {Question} question */
  confirm(cx, question) {
    this.question = question;
    this.sure.open();
    cx.notify();
  }

  // ---- drawing ----

  /** What can be ticked: beside each other, or a list that scrolls when there is much. */
  ticks({ key, options, state }) {
    const chosen = state.value().split("\n").filter(Boolean);
    const boxes = options.map(([value, label], i) =>
      Checkbox.new(`tick-${key}-${i}`)
        .label(label)
        .checked(chosen.includes(value))
        .on_change((on) => void state.set_value(options.map(([own]) => own).filter((own) => (own === value ? on : chosen.includes(own))).join("\n"))),
    );
    return options.length > 8 ? ScrollArea.new(`ticks-${key}`).h(160).child(Stack.new().spacing("xs").children(boxes)) : Row.new().spacing("md").flex_wrap().children(boxes);
  }

  field({ key, label, hint, kind, options, state, folder }) {
    const { form } = this;
    const control =
      kind === "many" ? this.ticks({ key, options, state }) :
      kind === "choice" ? Select.new(state).label(label).size("lg").on_change((_, cx) => void this.typed(cx)) : kind === "area" ? CodeEditor.new(state).label(label).height(300) : Input.new(state).label(label).size("lg");
    return Stack.new()
      .spacing("xs")
      .child(Text.new(label).weight("medium"))
      .child(folder ? Row.new().spacing("sm").child(control.flex_1().min_w_0()).child(browseButton(`browse-${key}`, (path) => this.form === form && state.set_value(path))) : control)
      .when(Boolean(hint), (it) => it.child(Text.new(hint).size("sm").ink("muted").wrap()));
  }

  overlays() {
    const { form, question } = this;
    const missing = form ? this.missing() : "";
    const warning = form?.warn?.(this.values()) ?? "";
    // The footer stays in view when the user scrolls a long form. Keep long core errors scrollable.
    const longError = this.problem.length > 100;
    const feedback = longError ? "See the error above the fields." : this.problem || (missing && this.changed() ? missing : "");
    return [
      form &&
        FormModal.new(this.dialog, form.title)
          .when(Boolean(form.description), (it) => it.description(form.description))
          .width(560)
          .submit_label(form.submit)
          .submit_disabled(missing !== "")
          .submitting(this.busy)
          .on_submit((cx) => void this.submit(cx))
          .on_close((_, cx) => void this.set(cx, { form: null, problem: "", busy: false, formGen: this.formGen + 1 }))
          .when(warning !== "", (it) => it.child(Text.new(warning).size("sm").ink("warning").wrap()))
          .when(longError, (it) => it.child(Text.new(this.problem).ink("danger").wrap()))
          .children(this.asked().map((field) => this.field(field)))
          .when(Boolean(feedback), (it) => it.footer_action(Text.new(feedback).size("sm").ink("danger").wrap().flex_1().min_w_0())),
      question &&
        ConfirmModal.new(this.sure, question.title, question.message)
          .confirm_label(question.label)
          .danger()
          .on_confirm((cx) => {
            const problem = question.check?.();
            if (problem) toast(problem, "warning");
            else this.do(cx, question.command, question.then);
          }),
    ].filter(Boolean);
  }

  /** The projects, each with settings and tools of its own, and the way to those of every project. */
  projectRail(shell) {
    const query = this.projectSearch.value().trim().toLowerCase();
    const { page } = this;
    // (Chats have tools of their own, and no settings)
    const all = page === "project_tools" ? this.allPlaces() : this.localProjects().map((project) => ({ id: project.id, name: nameOf(project), cwd: project.cwd ?? "", icon: "folder" })).toSorted((a, b) => a.name.localeCompare(b.name));
    const found = all.filter(({ name, cwd }) => `${name}\n${cwd}`.toLowerCase().includes(query));
    const entry = ({ id, name, icon }) => railRow({ icon, name, selected: id === this.planTarget.id, go: (cx) => this.pickProject(id, cx, page) }, id === this.current.id && Badge.new("On screen"));
    const every = railRow({ icon: "arrow-left", name: "All settings", go: (cx) => this.show(PAGES[0][0], cx) });
    return [...(query ? [] : [every, railTitle("Projects")]), ...found.map(entry)].reduce((shell, part) => shell.row(part), shell);
  }

  /** What there is to edit of the tools, a kind to a row, and the way back to where they are on. */
  toolsRail(shell) {
    const back = railRow({ icon: "arrow-left", name: "Tool Library", go: (cx) => this.show("library", cx) });
    const parts = TABS.tools.map((name, tab) => railRow({ icon: TOOL_ICONS[tab], name, selected: tab === this.tab, go: (cx) => this.turn(cx, { tab }) }));
    return [back, ...parts].reduce((shell, part) => shell.row(part), shell);
  }

  /** The list on the left of a page. */
  list() {
    switch (this.page) {
      case "project":
      case "project_tools":
        return this.projectRail(split("settings-projects", this.projectSearch)).empty_list("No matching projects", "Try another part of its name or folder.");
      case "library":
        return libraryRail(this);
      case "tools":
        return this.toolsRail(ListDetailShell.new("settings-tools", "").list_width(...RAIL));
      default:
        return this.rail(split("settings", this.search)).empty_list("No matching settings", "Try another word, or the name of an agent.");
    }
  }

  /** The pages in their groups, or what the search finds. */
  rail(shell) {
    const query = this.search.value().trim();
    if (query) return this.found().reduce((shell, one, i) => shell.row(this.result(one, i, query)), shell);
    const parts = GROUPS.flatMap((name) => [railTitle(name), ...PAGES.filter(([, , , , group]) => group === name).map((page) => this.entry(page))]);
    return parts.reduce((shell, part) => shell.row(part), shell);
  }

  /** @param {string[]} page */
  entry([page, label, icon]) {
    const waits = this.waiting(page);
    // (as long as the list is wide: the page has all of its name)
    return railRow({ icon, name: label.replace(/^Notifications, /, "Alerts, "), label, selected: page === this.page, go: (cx) => this.show(page, cx) }, waits > 0 && Badge.new(String(waits)).tone("warning"));
  }

  /** How many things on a page wait for the user. */
  waiting(page) {
    if (page === "harnesses") return (this.s.harness_overlays ?? []).filter(({ status }) => status === "pending").length;
    return page === "alerts" && this.s.updates?.offered ? 1 : 0;
  }

  found() {
    return search(index(this.s.items), this.search.value());
  }

  result(one, i, query) {
    const { id, place, label } = one;
    const page = placeName(place);
    return Row.new()
      .spacing("sm")
      .inset("sm", "xs")
      .label(id ? `${label}, in ${page}` : label)
      .selected(id !== "" && id === this.sought)
      .on_click((_, cx) => void this.go(cx, one))
      .child(
        Stack.new()
          .flex_1()
          .min_w_0()
          .child(HighlightedText.new(label, query))
          .when(page !== label, (it) => it.child(Text.new(id ? page : page.split(" › ")[0]).size("sm").ink("muted").truncate())),
      );
  }

  /** What the page applies to. */
  scopeOf(page) {
    if (this.globalTools) return "Global · All projects on this Mac";
    if (page !== "project") return SCOPE[page];
    const { id, name } = this.planTarget;
    return id ? `Project · ${name || id} only` : "Select a project to edit its settings";
  }

  /** A page under its name: what it applies to, the way back from the last change, and the way out. */
  detail() {
    const { page } = this;
    if (WHOLE[page]) return WHOLE[page](this);
    const undo = this.undoable && page !== "safety";
    const back = this.origin.value;
    const [, title, icon] = PAGES.find(([id]) => id === page);
    const drawn = sighted(this.sought, (cx) => this.set(cx, { sought: "" }), () => DRAW[page](this));
    return detail(
      header(this.cx,
        { id: "settings", icon, title, about: this.scopeOf(page), close: () => this.shell.close() },
        undo && button("undo", "Undo last change", (cx) => this.undo(cx), { variant: "subtle", icon: "undo-2", disabled: this.sending > 0 }),
        Boolean(back) && button("settings-return", `Return to ${back}`, () => this.shell.close(), { variant: "ghost", icon: "arrow-left" }),
      ),
      // by the visit: what is gone to is seen from its top
      body(`settings-${page}-${this.visits}`, drawn, "xl"),
    );
  }

  render() {
    if (!this.shell.is_open()) return div().hidden();
    // The rail can be resized independently of the window.
    const pane = div().id("settings-detail").size_full().on_size_change(({ width }, cx) => {
      const compact = width < 660;
      if (this.compact !== compact) this.set(cx, { compact });
    }).child(this.detail());
    return Stack.new()
      .child(
        frame(this.shell, "Settings", "settings")
          .on_close(() => void this.closed())
          .child(this.list().detail(pane)),
      )
      .children(this.overlays());
  }

  /** Enter in the search goes to the first of what it finds. */
  jump(cx) {
    const [first] = this.found();
    this.search.set_value("");
    if (first) this.go(cx, first);
  }

  undo(cx) {
    this.do(cx, { type: "ledger_undo", change_id: this.lastChange }, () => toast("Undone", "success"));
  }
}
