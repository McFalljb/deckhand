// Settings: its pages in groups over the window, open while `ui.settings_open` is true or the core has its
// focus on `settings` or a part of it. Every change is a command of the core's; what is shown is what the core
// then says. Closed, it watches nothing but whether to open.
//
// The pages are in their own files. Here is what they share: the states of the controls, which are each
// made once and drawn in one place, one form and one question for all of them, and how a command is sent.

import { View, div } from "gpui-kit";
import {
  Badge, Checkbox, CodeEditor, CodeEditorState, ConfirmModal, FormModal, HighlightedText, InlineEditState, Input, InputState, OverlayState, Row, ScrollArea, Select, SelectState, Stack, Text,
} from "deckhand-ui";
import { command, setUi, store, toast, watch } from "deckhand";
import { body, detail, frame, header, railRow, railTitle, split } from "../modals/chrome.js";
import { browseButton } from "../modals/folder.js";
import { alerts } from "./alerts.js";
import { appearance, layout, measured } from "./appearance.js";
import { atlas } from "./atlas.js";
import { harnesses } from "./harnesses.js";
import { instructions } from "./instructions.js";
import {
  GROUPS, HARNESSES, LIMITS, PAGES, elsewhere, focused, index, isOpen, nameOf, placeFor, placeName, placeOf, search, targetOf, titled,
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
/** @typedef {{ title: string, message: string, label: string, command: Command | Command[], then?: (data: any, cx: any) => void }} Question */

/** @type {Record<string, (v: any) => any[]>} */
const DRAW = { appearance, layout, sessions, alerts, harnesses, instructions, tools, project, atlas, safety, web };
const SCOPE = {
  appearance: "On this Mac, for every project.",
  layout: "On this Mac, for every project.",
  sessions: "On this Mac, for every project.",
  alerts: "On this Mac.",
  harnesses: "For every project. A project can have its own choices.",
  instructions: "What agents read before anything else.",
  tools: "For every project, or the one you choose.",
  project: "",
  atlas: "On this Mac, for every project.",
  safety: "On this Mac. Only you can change these, never an agent.",
  web: "Who can reach this Mac, and what it can reach.",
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

const LIBRARY = { value: "0", label: "Library (every project)" };
const NO_PROJECT = { value: "0", label: "Choose a project…" };
/** What a list of tools can be cut down to. */
const FILTERS = [["all", "All"], ["on", "On here"], ["off", "Off here"], ["library", "Library"], ["local", "Project only"], ["review", "Needs review"], ["archived", "Archived"]];
/** How long a title may be on the button that leads back to it. */
const RETURN_MAX = 28;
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
    this.priorFocus = ""; // the core's focus when Settings opened, so early Escape still cancels in-flight set_focus("settings")

    // drawn again when any of these changes, while it is open: closed they are all null
    const shown = (select) => watch((s) => (isOpen(s) || this.shell.is_open() ? select(s) : null));
    this.opened = watch(isOpen);
    this.reads = 0;
    this.seen = watch(() => this.reads);
    this.settings = shown((s) => s.settings);
    this.status = shown((s) => s.status);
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

    this.page = PAGES[0][0];
    this.search = InputState.new("Search settings");
    this.search.on("change", (_, cx) => cx.notify());
    this.search.on("submit", (_, cx) => this.jump(cx));
    /** The project chosen in the list of Project Settings; 0 is the one on screen. */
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
    this.finder = InputState.new("Find by name, file or project");
    this.finder.on("change", (_, cx) => this.sift(cx));
    /** How many of each long list are shown, once more of it was asked for (`paged`). @type {Record<string, number>} */
    this.pages = {};
    this.traced = null; // `{ tool, project, in }`: one tool in every project
    this.tracing = "";
    this.comparing = false;
    this.compared = null; // `{ project, workspaces, tools }`
    this.differing = true; // of what is compared, only what differs
    this.verified = null;
    this.verifyGen = 0; // of what a skill is checked for
    this.checked = "";
    /** How fast the window draws, as it was last looked up; `null` where nothing measures it. */
    this.perf = null;
    /** The catalog as it was last read, its tools by their ids, and the project it is of. */
    this.listed = { project: -1, catalog: null, byId: new Map() };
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

  /** The tab of the page that is shown. */
  get tab() {
    return this.tabs[this.page] ?? 0;
  }

  set tab(tab) {
    this.tabs = { ...this.tabs, [this.page]: tab };
  }

  /** The project the tools are shown for, listed, made, copied and checked in; 0 is the library. */
  get project() {
    return this.page === "project" ? this.planTarget.id : Number(this.scope.value() || 0);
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
    const chosen = this.page === "project" && this.projectOf(this.picked);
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

  localProjects(items = this.projects.value) {
    return (items ?? []).filter((project) => project.id && !project.machine && !project.missing && project.group !== "chats");
  }

  // ---- open and closed ----

  /**
   * Opens and closes it with the store. It runs for each change, in a selector: it must not change the store
   * itself, or the watches after it would hear of the changes in the wrong order.
   */
  follow(s) {
    const [was, now] = [this.place, placeOf(s)];
    const asked = now.asked && !was.asked;
    if (now.focused && !asked && this.pointed === "") return this.up ? this.where : ""; // it was closed here, and the core has yet to hear
    if (now.focused) {
      this.priorFocus = "";
      if (s.ui?.settings_pending === true) Promise.resolve().then(() => setUi({ settings_pending: null }));
    }
    this.place = now;
    if (asked || (now.focused && (now.widget !== was.widget || now.target !== was.target))) this.enter(s);
    else if (this.up && elsewhere(was, now, this.pointed === "settings")) this.drop();
    if (!this.up) return "";
    if (now.settings !== was.settings || now.status !== was.status) this.sync(s);
    if (now.projects !== was.projects) {
      const { project } = this;
      this.offerScopes(s);
      if (project !== this.project) {
        this.pages = {};
        this.refresh(); // it is gone: the library's are shown
      }
    }
    if (this.planFor !== this.planTarget.id) {
      Object.assign(this, { planFor: this.planTarget.id, planned: null, planGen: this.planGen + 1, pages: {} });
      if (this.page === "project") this.refresh();
    }
    if (this.pairing?.code) this.paired();
    return this.where;
  }

  /** What is shown, for the watch that draws it again. */
  get where() {
    return [this.page, this.harness, this.tab, this.sought, this.visits].join(":");
  }

  /** Opens it, or goes to what the core points at now. */
  enter(s) {
    const [now, opens, was] = [placeOf(s), !this.up, this.where];
    this.visit(targetOf(s));
    if (opens) {
      this.up = true;
      this.openGen += 1;
      this.planFor = this.planTarget.id;
      this.priorFocus = s.navigation?.focus_widget ? `${s.navigation.focus_widget}:${s.navigation.focus_target ?? ""}` : "";
      this.sync(s, true);
      this.offerScopes(s);
      this.shell.open();
    } else if (was !== this.where) {
      this.sync(s);
    }
    // the core gathers what the pages show (models, skills, plugins, subagents) only while it has its focus here
    if (now.widget === "shortcuts" || (opens && (this.pointed ?? (focused(s) ? "settings" : "")) === "")) this.point("settings");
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
    Object.assign(this, { pairing: null, clock: undefined, granting: null, planned: null, unfolded: "", sought: "", tracing: "", traced: null, comparing: false, compared: null, form: null, question: null, pages: {}, picked: 0 });
    this.search.set_value("");
    this.projectSearch.set_value("");
    this.finder.set_value("");
    const now = store.getState();
    const pending = now.ui?.settings_pending === true;
    if (now.ui?.settings_open || pending) setUi({ settings_open: false, ...(pending ? { settings_pending: null } : {}) });
    const nowFocus = now.navigation?.focus_widget ? `${now.navigation.focus_widget}:${now.navigation.focus_target ?? ""}` : "";
    const otherFocus = Boolean(nowFocus) && !focused(now) && nowFocus !== this.priorFocus;
    if (!otherFocus && ((this.pointed ?? (focused(now) ? "settings" : "")) !== "" || pending)) this.point("");
    else if (otherFocus && this.pointed === "settings") this.pointed = undefined;
    this.priorFocus = "";
  }

  /** Tells the core to have its focus on Settings, or on nothing. Its answer comes after the change it made. */
  async point(widget) {
    const own = (this.pointGen += 1);
    this.pointed = widget;
    const result = await command({ type: "set_focus", widget });
    if (own === this.pointGen) this.pointed = undefined;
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
    Object.assign(this, { page, sought: target === "project_files" ? "" : target, unfolded: "", pages: {}, visits: this.visits + 1, picked: 0 });
    if (page === "harnesses" && tab) this.harness = String(tab);
    else if (tab !== undefined) this.tab = tab;
    else if (page === "tools" && target === "tools") this.tab = 0;
  }

  /** Goes to what a search found. */
  go(cx, { id, place }) {
    this.visit(place.split(".")[0]);
    const { page, tab } = this.partsOf(place);
    if (page === "harnesses") this.harness = tab || this.harness;
    else if (tab) this.tab = Number(tab);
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

  /** Shows the settings of another project. */
  pickProject(id, cx) {
    this.picked = id;
    Object.assign(this, { planFor: this.planTarget.id, planned: null, planGen: this.planGen + 1 });
    this.show("project", cx);
  }

  /** Shows another part of the page. */
  turn(cx, part) {
    Object.assign(this, { ...part, unfolded: "", sought: "", pages: {}, verified: null, tracing: "", traced: null, visits: this.visits + 1 });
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
  }

  /** Shows the details of one thing, or hides them. */
  unfold(id, cx) {
    this.set(cx, { unfolded: this.unfolded === id ? "" : id, verified: null, tracing: "", traced: null });
  }

  // ---- commands ----

  /**
   * Sends a command and says why when it is refused. What the core asks the user first is asked by the
   * window itself: a control then goes back to what is set until the answer. When Settings was closed before
   * the answer, nothing comes of it but the reason of a refusal.
   * @param {Command | Command[]} requests one, or some to do in turn until one is refused
   * @param {(data: any, cx: any) => void} [then]
   * @param {(error: string, cx: any) => boolean} [refused] whether it did something about a refusal: then it is not said
   */
  do(cx, requests, then, refused) {
    const { openGen } = this;
    cx.spawn(async (cx) => {
      let result;
      for (const request of [requests].flat()) {
        result = await command(request);
        if (!result.ok) break;
      }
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
    this.do(cx, request, (data, cx) => own === this.formGen && ask(data, cx));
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

  /** Reads again what the store does not have, for the page that shows it. */
  refresh() {
    if (!this.shell.is_open()) return;
    const { page, project } = this;
    if (page === "tools" || page === "project") {
      this.read({ type: "catalog_list", project_id: project }, (catalog) => (this.listed = { project, catalog, byId: new Map((catalog?.tools ?? []).map((tool) => [tool.resolution.id, tool])) }));
      if (this.tracing) this.trace(this.tracing);
      if (this.comparing) this.compare();
    }
    if (page === "tools" && this.manages) this.read({ type: "adoption_list" }, (backups) => (this.backups = backups));
    if (page === "safety") this.read({ type: "grant_list" }, (access) => (this.access = access));
    if (page === "sessions" || page === "harnesses") this.read({ type: "get_state" }, (state) => (this.core = state));
    if (page === "layout") this.perf = measured();
  }

  /** Reads what one tool is in every project, and why. */
  trace(tool) {
    const { project } = this;
    this.tracing = tool;
    this.read({ type: "catalog_list", project_id: project, trace: tool }, (data) => tool === this.tracing && (this.traced = { tool, project, error: data?.error, in: data?.trace?.in ?? [] }), "trace");
  }

  /** Reads every tool in every project. */
  compare() {
    const { project } = this;
    this.comparing = true;
    this.read({ type: "catalog_list", project_id: project, compare: true }, (data) => (this.compared = { error: data?.error, workspaces: [], tools: [], ...data?.compare }), "compare");
  }

  /**
   * What is read when it opens is asked for in a selector, which has no `cx` to notify. The number of reads is
   * watched instead, and the store told to look. An answer is kept if it is the last that was asked for.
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
    keep(result.ok ? result.data : { error: result.error || "The core did not answer" });
    this.reads += 1;
    setUi({});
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
      let result;
      for (const request of requests) {
        result = await command(request);
        if (!result.ok) break;
      }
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
          .children(this.asked().map((field) => this.field(field)))
          .when(missing !== "" && this.changed(), (it) => it.child(Text.new(missing).size("sm").ink("muted").wrap()))
          .when(warning !== "", (it) => it.child(Text.new(warning).size("sm").ink("warning").wrap()))
          .when(this.problem !== "", (it) => it.child(Text.new(this.problem).ink("danger").wrap())),
      question &&
        ConfirmModal.new(this.sure, question.title, question.message)
          .confirm_label(question.label)
          .danger()
          .on_confirm((cx) => void this.do(cx, question.command, question.then)),
    ].filter(Boolean);
  }

  /** The projects, each with settings of its own, and the way to those of every project. */
  projectRail(shell) {
    const query = this.projectSearch.value().trim().toLowerCase();
    const all = this.localProjects().toSorted((a, b) => nameOf(a).localeCompare(nameOf(b)));
    const found = all.filter((project) => `${nameOf(project)}\n${project.cwd ?? ""}`.toLowerCase().includes(query));
    const entry = (project) =>
      railRow({ icon: "folder", name: nameOf(project), selected: project.id === this.planTarget.id, go: (cx) => this.pickProject(project.id, cx) }, project.id === this.current.id && Badge.new("On screen"));
    const every = railRow({ icon: "arrow-left", name: "All settings", go: (cx) => this.show(PAGES[0][0], cx) });
    return [...(query ? [] : [every, railTitle("Projects")]), ...found.map(entry)].reduce((shell, part) => shell.row(part), shell);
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
    return page === "project" ? (this.planTarget.id ? `Only in ${this.planTarget.name}.` : "") : SCOPE[page];
  }

  /** A page under its name: what it applies to, the way back from the last change, and the way out. */
  detail() {
    const { page } = this;
    const undo = this.s.undo?.change_id > 0 && page !== "safety";
    const back = this.origin.value;
    const [, title, icon] = PAGES.find(([id]) => id === page);
    const drawn = sighted(this.sought, (cx) => this.set(cx, { sought: "" }), () => DRAW[page](this));
    return detail(
      header(
        { id: "settings", icon, title, about: this.scopeOf(page), close: () => this.shell.close() },
        undo && button("undo", "Undo last change", (cx) => this.undo(cx), { variant: "subtle", icon: "undo-2" }),
        Boolean(back) && button("settings-return", `Return to ${back}`, () => this.shell.close(), { variant: "ghost", icon: "arrow-left" }),
      ),
      // by the visit: what is gone to is seen from its top
      body(`settings-${page}-${this.visits}`, drawn, "xl"),
    );
  }

  render() {
    if (!this.shell.is_open()) return div().hidden();
    const list =
      this.page === "project"
        ? this.projectRail(split("settings-projects", this.projectSearch)).empty_list("No matching projects", "Try another part of its name or folder.")
        : this.rail(split("settings", this.search)).empty_list("No matching settings", "Try another word, or the name of an agent.");
    return Stack.new()
      .child(
        frame(this.shell, "Settings", "settings")
          .on_close(() => void this.closed())
          .child(list.detail(this.detail())),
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
    this.do(cx, { type: "ledger_undo", change_id: this.s.undo.change_id }, () => toast("Undone", "success"));
  }
}
