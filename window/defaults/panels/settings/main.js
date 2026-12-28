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
import { shallow } from "../../lib/store.js";
import { RAIL, body, detail, frame, header, railRow, railTitle, split } from "../modals/chrome.js";
import { browseButton } from "../modals/folder.js";
import { alerts } from "./alerts.js";
import { appearance, layout, measured } from "./appearance.js";
import { atlas } from "./atlas.js";
import { editor } from "./editor.js";
import { harnesses } from "./harnesses.js";
import { instructions } from "./instructions.js";
import { CHATS, gathered, library, libraryRail, projectTools, toPlace } from "./library.js";
import {
  GROUPS, HARNESSES, LIMIT, LIMITS, PAGES, SHOWN, TABS, able, described, elsewhere, focusOf, focused, held, index, isOffline, isOpen, placeFor, placeName, placeOf, projectOnScreen, search, targetOf, titled, valueOf, viewsOf, went, whyNot,
} from "./model.js";
import { button, sighted } from "./parts.js";
import { project } from "./project.js";
import { loses, named, safety } from "./safety.js";
import { sessions } from "./sessions.js";
import { switchOf } from "./switches.js";
import { tools } from "./tools.js";
import { web } from "./web.js";

/** @typedef {import("gpui-kit").Context} Context */
/** @typedef {ReturnType<typeof viewsOf>} Shown */
/** What is sent. @typedef {import("../../lib/protocol.gen.js").Command} Command */
/** @typedef {import("../../lib/store.js").Ended & { replies?: object[] }} Ended */
/** What the core answered: whoever asked knows what it has. @typedef {(data: object, cx: Context, replies?: object[]) => void} Then */
/** @typedef {import("gpui-kit").Element} Element */
/** @typedef {Record<string, string>} Values */
/** `refused` of a form: what it did about that, in words, or "" for the core's own. */
/** A field of a form. `folder`: its text is a folder of this Mac, which can be chosen too. Of `many`, several of `options` can be ticked: its value is theirs, a line to each. @typedef {{ key: string, label: string, hint?: string, value?: string, kind?: "text" | "choice" | "area" | "many", options?: string[][], optional?: boolean, folder?: boolean, when?: (values: Values) => boolean }} Field */
/** @typedef {{ title: string, description?: string, submit: string, fields: Field[], run: (values: Values) => Command | Command[], saved?: (values: Values, reply: object) => void, check?: (values: Values) => string, warn?: (values: Values) => string, summary?: (values: Values) => string, then?: Then, refused?: (ended: Ended, cx: Context) => string }} Form */
/** @typedef {{ title: string, readonly message: string, label: string, command: Command | Command[], check?: () => string, then?: Then }} Question */

/** @type {Record<string, (v: Settings) => unknown[]>} */
const DRAW = { appearance, layout, sessions, editor, alerts, harnesses, instructions, tools, project, atlas, safety, web };
/** The pages with a bar of their own, over a list that is about one thing. @type {Record<string, (v: Settings) => Element>} */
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
/** @type {import("../../lib/protocol.gen.js").NoticeSound[]} */
const SOUNDS = ["none", "tink", "glass", "pop", "ping", "purr", "hero", "bottle", "basso"];
const WIDTHS = [240, 280, 320, 400, 480, 560];
const RETENTION = [30, 90, 365, 0];

/** `[value, label]` rows, with the value that is set when they do not have it. */
const withValue = (options, value, label = titled) => (value === "" || options.some(([own]) => own === value) ? options : [...options, [value, label(value)]]);

const noticeOf = ({ settings }, kind) => valueOf(settings, "notifications")?.[kind];
const daysOf = ({ settings }) => String(settings?.memory_days ?? "");
const widthOf = ({ navigation }) => String(Math.round(navigation?.right_width ?? 0) || "");
const modelOf = ({ atlas }) => atlas?.model ?? "";
const listenOf = ({ settings }) => {
  const at = settings?.web.listen;
  return at && "address" in at ? at.address : "";
};

/** The dropdowns that show a value of the core's: which page draws it, which value it is, and what it offers. @type {Record<string, [string, (views: Shown) => string, (views: Shown) => string[][]]>} */
const DROPDOWNS = {
  width: ["layout", widthOf, (views) => withValue(WIDTHS.map((width) => [String(width), `${width} px`]), widthOf(views), (width) => `${width} px`)],
  model: ["atlas", modelOf, (views) => withValue([["", "pi's own default"], ...(views.tools?.harnesses.find(({ harness }) => harness === "pi")?.models ?? []).map((model) => [model, model])], modelOf(views), String)],
  retention: ["atlas", daysOf, (views) => withValue(RETENTION.map((days) => [String(days), days ? `${days} days` : "Unlimited"]), daysOf(views), (days) => `${days} days`)],
  ...Object.fromEntries(
    NOTICES.flatMap((kind) => [
      [`sound_${kind}`, ["alerts", (views) => noticeOf(views, kind)?.sound ?? "", () => SOUNDS.map((sound) => [sound, titled(sound)])]],
      [`os_${kind}`, ["alerts", (views) => noticeOf(views, kind)?.system ?? "", () => DELIVERY]],
    ]),
  ),
};

/** The values that are edited in place: which page draws it, its label, and what it is now. @type {Record<string, [string, string, (views: Shown) => string | number | undefined]>} */
const EDITS = {
  agent_name: ["atlas", "Atlas's name", ({ atlas }) => atlas?.name],
  pi_path: ["atlas", "pi for jobs", ({ settings }) => settings?.job_pi],
  web_listen: ["web", "Address", listenOf],
  stall_minutes: ["tools", "Stands still after (minutes)", ({ settings }) => valueOf(settings, "stall_minutes")],
  subagent_hours: ["tools", "At work at most (hours)", ({ settings }) => valueOf(settings, "subagent_hours")],
  ...Object.fromEntries(Object.entries(LIMITS).map(([id, [label]]) => [id, ["atlas", label, ({ jobs }) => jobs?.limits[LIMIT[id]]]])),
};

const LIBRARY = { value: "0", label: "Every project" };
/** What a list of tools can be cut down to. */
const FILTERS = [["all", "All"], ["library", "Library"], ["local", "Project only"], ["review", "Needs review"], ["archived", "Archived"]];
/** An icon for each part of the page about the tools themselves (`TABS.tools`). */
const TOOL_ICONS = ["book-open", "network", "blocks", "bot", "package", "copy"];
/** How long a title may be on the button that leads back to it. */
const RETURN_MAX = 28;
/** The tabs of it that show what the store does not have: the prompts and what was removed, the templates of subagents, and a project's own choices. */
const [SKILLS, SUBAGENTS, SETUPS] = ["Skills & prompts", "Subagents", "Project setups"].map((name) => TABS.tools.indexOf(name));
/** The pages that show what may be changed elsewhere too: they are read again when something was. */
const FOLLOWS = ["safety", "library", "project_tools", "instructions", "tools", "project"];
/** What only reads or shows something: nothing that Undo would be asked for. */
const LOOKS = ["file.open", "file.reveal_outside", "library.instruction_plan", "project.rescan", "setup.open", "skill.verify", "token.copy_control", "update.check", "workspace.open"];
const looks = (/** @type {{ type: string }} */ { type }) => LOOKS.includes(type);
const SECOND = 1000;
/** Sends one. @type {(request: Command) => Promise<Ended>} */
const ask = async (request) => {
  const state = store.getState();
  if (isOffline(state)) return { end: "not_run", why: "offline" };
  if (!state.views.actions?.can.includes(request.type)) return { end: "not_run", why: "not_allowed" };
  return command(/** @type {import("../../lib/store.js").PanelCommand} */ (request));
};

/** The fields of a form that only a view of this has: the ones ticked. As the kit's states, but its own. */
const manyState = (heard) => {
  let own = "";
  return { value: () => own, set_value: (value) => ((own = value), heard()) };
};

/** What the button that closes Settings goes back to: the session on screen, or its project. */
function origin(s) {
  const { desk, sessions, projects } = s.views;
  const name = sessions?.[desk?.session]?.title || projects?.[projectOnScreen(s)]?.name || "";
  return name.length > RETURN_MAX ? `${name.slice(0, RETURN_MAX - 1).trimEnd()}…` : name;
}

/** How a setting that would lift a refusal is named, what is sent for it, and what that takes away: nothing to send where only the user can say to what. @param {Settings} v @param {import("../../lib/protocol.gen.js").SettingRef} ref */
function lifting(v, ref) {
  if (ref.kind === "setting") return { said: described(SHOWN.set[ref.name]).label };
  if (ref.kind === "switch") {
    const found = switchOf(ref.command);
    return found ? { said: `turn on “${described(found.id).label}”`, send: found.on } : {};
  }
  const { change, place } = ref;
  const where = "project" in place ? v.views.projects?.[place.project]?.name ?? "that project" : "every project";
  return { said: `${named(change)}, in ${where}`, takes: loses(v, ref), send: /** @type {Command} */ ({ type: "policy.set", change, place }) };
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
    this.pointGen = 0; // of where this window's focus is told to be
    /** @type {string | undefined} */
    this.pointed = undefined; // where it was told to, until it answers
    this.turning = false; // whether that is for a page the window asked for: what the core points at before it answers was pressed before
    this.priorFocus = ""; // the core's focus when Settings opened, so early Escape still cancels in-flight set_focus("settings")

    // drawn again when any of these changes, while it is open: closed they are all null
    const shown = (select) => watch((s) => (isOpen(s) || this.shell.is_open() ? select(s) : null));
    this.opened = watch(isOpen);
    this.reads = 0;
    this.seen = watch(() => this.reads);
    /** What the pages show of the core's views: `views`. */
    this.now = watch((s) => (isOpen(s) || this.shell.is_open() ? viewsOf(s) : null), shallow);
    /** The project on screen; none for a chat. The sidebar may have another one selected. */
    this.here = shown(projectOnScreen);
    /** The session on screen. */
    this.session = shown((s) => s.views.desk?.session);
    /** How the editors are, as the window keeps it. */
    this.editor = shown((s) => s.ui?.editor);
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
    this.codeGen = 0; // of those hidden by hand: one asked for before that is not shown
    /** The rules for the harnesses' setup, as last read. @type {(Partial<import("../../lib/protocol.gen.js").AgentRuleListReply> & { error?: string }) | null} */
    this.rules = null;
    /** The tools of the place that the page is about, as last read. @type {(ReturnType<typeof gathered> & { project: string | 0 }) | null} */
    this.projectTools = null;
    this.formerHome = ""; // the main folder before the one chosen here
    this.finder = InputState.new("Find a tool");
    this.finder.on("change", (_, cx) => this.sift(cx));
    /** How many of each long list are shown, once more of it was asked for (`paged`). @type {Record<string, number>} */
    this.pages = {};
    this.by = "tool"; // how the Tool Library is looked through: a tool's places, or a place's tools
    this.kind = 0; // of its tools (`KINDS`)
    this.folded = false; // whether that kind's list is folded away, to get to the next
    this.chosen = ""; // the tool that is shown in it; "" is the first of its kind
    /** What a starting point comes with, beside what the user made of it, as last asked for. @type {import("../../lib/protocol.gen.js").ProfileRow | null} */
    this.original = null;
    this.placed = /** @type {string | 0} */ (0); // the place that is shown in it; 0 is what every project starts with
    this.fresh = false; // whether the tools were read, or compared, since the last change
    /** The change that Undo takes back: the last thing that was done here, "" when that is in no history. @type {import("../../lib/protocol.gen.js").ChangeId | ""} */
    this.lastChange = "";
    this.sending = 0; // how many changes the core has not answered
    this.stale = false; // whether one of them was refused, and a control still shows what it asked for
    /** What the last check of a skill said, and the skill and the project it was of. @type {(Partial<import("../../lib/protocol.gen.js").SkillVerifyReply> & { skill: string, project: string | 0 }) | null} */
    this.verified = null;
    this.verifyGen = 0; // of what a skill is checked for
    this.checked = "";
    /** How fast the window draws, as it was last looked up; `null` where nothing measures it. */
    this.perf = null;
    /** What a subagent can be made from, as last read. @type {(Partial<import("../../lib/protocol.gen.js").AgentProfileListReply> & { error?: string }) | null} */
    this.templates = null;
    /** What agents read before anything else, and the files that were put away for it, as last read. @type {(Partial<import("../../lib/protocol.gen.js").InstructionsReply> & { error?: string }) | null} */
    this.instructions = null;
    /** @type {(Partial<import("../../lib/protocol.gen.js").AdoptionsReply> & { error?: string }) | null} */
    this.adoptions = null;
    /** What an agent gets as instructions, as it was last read: `id` and `name` are the project's. @type {{ harness: string, id: string | 0, name: string, plan: import("../../lib/protocol.gen.js").InstructionPlanRow } | null} */
    this.planned = null;
    this.planGen = 0; // of what is read for it
    this.planFor = 0; // the project it is read for
    /** What agents may change without asking, and what was changed, as last read. @type {(Partial<import("../../lib/protocol.gen.js").GrantsReply> & { error?: string }) | null} */
    this.access = null;
    /** @type {(Partial<import("../../lib/protocol.gen.js").LedgerReply> & { error?: string }) | null} */
    this.history = null;
    /** The project whose permissions are shown; "" is every project. @type {import("../../lib/protocol.gen.js").ProjectId | ""} */
    this.ruled = "";

    // empty until it opens, and then as the core has them (`sync`)
    this.selects = Object.fromEntries(Object.keys(DROPDOWNS).map((key) => [key, SelectState.new([], [])]));
    this.scope = SelectState.new([LIBRARY.value], [LIBRARY.label], LIBRARY.value);
    this.filters = {
      state: SelectState.new(FILTERS.map(([id]) => id), FILTERS.map(([, label]) => label), "all"),
      harness: SelectState.new(["", ...Object.keys(HARNESSES)], ["Every harness", ...Object.values(HARNESSES).map(({ name }) => name)], ""),
    };
    this.edits = Object.fromEntries(Object.entries(EDITS).map(([key, [, label]]) => [key, InlineEditState.new(label, "")]));
    /** @type {Record<string, string>} */
    this.synced = {};
    /** @type {(Omit<Form, "fields"> & { fields: (Field & { state: { value(): string | null, set_value(value: string): void } })[] }) | null} */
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
    this.place = placeOf({ views: {} });
    watch((s) => this.follow(s));
  }

  // ---- what the pages read ----

  /** What there is of the core's views, before it sent them too. @returns {Partial<Shown>} */
  get views() {
    return this.now.value ?? {};
  }

  /** Whether a command may be sent now. What the core allows is not known before it was read. @param {import("../../lib/protocol.gen.js").CommandName} type */
  may(type) {
    return !held(this) && this.views.actions?.can.includes(type) === true;
  }

  /** Whether the last thing that was done here can be taken back: nothing was changed after it, by whoever. */
  get undoable() {
    return this.lastChange !== "" && this.views.atlas?.last_change === this.lastChange;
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
    return this.ofProject ? this.planTarget.id : (this.views.projects?.[this.scope.value()]?.project ?? 0);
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
    return id ? this.localProjects().find((project) => project.id === id) : undefined;
  }

  /** The project a page is about: the one chosen in Project Settings, else the one on screen. Its id is 0 when there is none. */
  get planTarget() {
    const chosen = this.page === "project_tools" ? this.placeAt(this.picked) : this.page === "project" && this.projectOf(this.picked);
    return chosen ? { id: chosen.id, name: chosen.name, workspace: chosen.cwd } : this.current;
  }

  /** The project on screen, or Chats for a session without one. */
  get current() {
    const { name = "", folder = "" } = this.views.projects?.[this.here.value] ?? {};
    if (this.here.value) return { id: this.here.value, name, workspace: folder };
    return this.session.value ? { id: CHATS.id, name: CHATS.name, workspace: "" } : { id: 0, name: "", workspace: "" };
  }

  /** The tools of the place that is shown, as last read; `undefined` while that is another place's. */
  get kit() {
    return this.projectTools?.project === this.project ? this.projectTools : undefined;
  }

  /** The projects of this Mac that are there. (An id with `@` in it is another machine's.) */
  localProjects(projects = this.views.projects) {
    return Object.entries(projects ?? {})
      .filter(([id, { missing }]) => !id.includes("@") && !missing)
      .map(([, one]) => ({ id: one.project, name: one.name, cwd: one.folder, icon: one.dock ? "dry-dock" : "folder", hidden: one.hidden || one.temporary }))
      .toSorted((a, b) => a.name.localeCompare(b.name));
  }

  /** Where tools are on or off: Chats, and the projects of this Mac. `aside`: a hidden one that has no choices of its own and is not on screen. */
  allPlaces() {
    const { id: here } = this.current;
    return [CHATS, ...this.localProjects().map(({ hidden, ...one }) => ({ ...one, aside: hidden && one.id !== here && !this.kit?.own.has(one.id) }))];
  }

  /** Those the library lists. */
  places() {
    return this.allPlaces().filter(({ aside }) => !aside);
  }

  placeAt(id) {
    return id === CHATS.id ? CHATS : this.projectOf(id);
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
    if (!shallow(now.views, was.views)) this.sync(s);
    if (now.views.projects !== was.views.projects) {
      const chosen = () => (this.page === "library" || this.ofProject ? this.project : this.scope.value());
      const project = chosen();
      this.offerScopes(s);
      if (this.placed && !this.placeAt(this.placed)) this.placed = 0;
      if (project !== chosen()) {
        this.pages = {};
        this.refresh(); // it is gone: the library's are shown
      } else if (this.page === "library" && this.localProjects(now.views.projects).map(({ id }) => id).join() !== this.localProjects(was.views.projects).map(({ id }) => id).join()) this.refresh(); // of a new or returning one nothing is known
    }
    if ((was.views.offline && !now.views.offline) || (!was.views.actions && now.views.actions)) this.refresh();
    if (this.planFor !== this.planTarget.id) {
      Object.assign(this, { planFor: this.planTarget.id, planned: null, planGen: this.planGen + 1, pages: {} });
      if (this.ofProject) this.refresh();
    }
    if (FOLLOWS.includes(this.page) && now.views.atlas?.last_change !== was.views.atlas?.last_change) this.refresh(); // (something new was changed, or undone)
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
      this.priorFocus = focusOf(s);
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
    if (opens || was !== this.where) this.refresh(opens);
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
    this.clock?.cancel();
    Object.assign(this, { pairing: null, clock: undefined }); // (now: opened again at once, `closed` is left out)
    return true;
  }

  /** It is closed: say so to whoever had it open. */
  closed() {
    this.ended();
    Object.assign(this, { access: null, history: null, ruled: "", planned: null, unfolded: "", sought: "", instructions: null, adoptions: null, templates: null, fresh: false, projectTools: null, original: null, by: "tool", kind: 0, folded: false, chosen: "", placed: 0, form: null, question: null, pages: {}, picked: 0 });
    this.search.set_value("");
    this.projectSearch.set_value("");
    this.finder.set_value("");
    const now = store.getState();
    const pending = now.ui?.settings_pending === true;
    if (now.ui?.settings_open || pending) setUi({ settings_open: false, settings_page: null, ...(pending ? { settings_pending: null } : {}) });
    const nowFocus = focusOf(now);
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
    const state = store.getState();
    if (isOffline(state) || !state.views.actions?.can.includes("view.focus")) return;
    const own = (this.pointGen += 1);
    Object.assign(this, { pointed: widget, turning });
    const ended = await ask({ type: "view.focus", widget });
    if (own === this.pointGen) {
      Object.assign(this, { pointed: undefined, turning: false });
      const s = store.getState();
      if (turning && this.up && targetOf(s)) {
        this.enter(s);
        setUi({});
      } else if (widget === "" && focused(s)) setUi({}); // it is asked for again already, which follow() took for the old focus
    }
    if (!went(ended)) toast(whyNot(ended), "danger");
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
    Object.assign(this, { page, sought: ["project_files", "library", "project_tools"].includes(target) ? "" : target, unfolded: "", pages: {}, visits: this.visits + 1, picked: 0, ruled: "", pairing: null });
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
    if (this.page === "tools") this.offerScopes(s);
    this.refresh();
    cx.notify();
  }

  partsOf(place) {
    const [page, tab = ""] = place.split(".");
    return { page, tab };
  }

  show(page, cx) {
    Object.assign(this, { page, unfolded: "", sought: "", pages: {}, visits: this.visits + 1, ruled: "", pairing: null });
    const s = store.getState();
    this.sync(s);
    if (page === "tools") this.offerScopes(s);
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
    Object.assign(this, { ...part, unfolded: "", sought: "", pages: {}, verified: null, visits: this.visits + 1, pairing: null });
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
    this.set(cx, { unfolded: this.unfolded === id ? "" : id, verified: null });
  }

  // ---- commands ----

  /**
   * Sends a command and says why when it is refused. What the core asks the user first is asked by the window itself: it
   * ends when they have answered. When Settings was closed before that, nothing comes of it but the reason of a refusal.
   * @param {Command | Command[]} requests one, or some to do in turn until one is refused
   * @param {Then} [then]
   * @param {(ended: Ended, cx: Context) => boolean} [refused] whether it did something about a refusal: then it is not said
   * @param {boolean} [reads] whether it only reads something
   */
  do(cx, requests, then, refused, reads) {
    const { openGen } = this;
    this.fresh = false; // the tools are read again after this, and what is still to come of them is from before it
    this.readGen["library.tools"] = (this.readGen["library.tools"] ?? 0) + 1;
    cx.spawn(async (cx) => {
      const ended = await this.send(cx, [requests].flat(), reads);
      const here = openGen === this.openGen && this.up && this.shell.is_open();
      if (!went(ended) && !(here && refused?.(ended, cx))) this.tell(cx, ended, here);
      if (!here) return;
      if (went(ended)) then?.(ended.end === "ok" ? ended.reply : {}, cx);
      else this.stale = true;
      // a control goes back to what is set, but not while a newer change of the user's is under way
      if (this.stale && this.sending === 0) {
        Object.assign(this, { stale: false, synced: {} });
        this.sync(store.getState(), true);
      }
      this.refresh();
      cx.notify();
    });
  }

  /** Says why something was not done. @param {Ended} ended */
  tell(cx, ended, here = true) {
    if (here && this.offer(cx, ended)) return;
    const why = whyNot(ended);
    if (why) toast(why, ended.end === "unknown" ? "warning" : "danger");
  }

  /**
   * Where the core says what would allow what it refused (`lift`), that is offered: every setting by its name, changed only
   * when the user says so. False when there is nothing to offer.
   * @param {Ended} ended
   */
  offer(cx, ended) {
    const lift = ended.end === "refused" && ended.refusal.lift;
    if (!lift || this.sure.is_open()) return false;
    const refs = [lift.setting, ...lift.also];
    const all = refs.map((ref) => lifting(this, ref));
    if (!all.every(({ send }) => send)) return false;
    const why = whyNot(ended);
    const self = this;
    this.confirm(cx, {
      title: "Allow it?",
      get message() {
        const now = refs.map((ref) => lifting(self, ref));
        return [`${why} It takes: ${now.map(({ said }) => said).join("; ")}.`, ...now.map(({ takes }) => takes)].filter(Boolean).join(" ");
      },
      label: "Change that",
      command: all.map(({ send }) => send),
      then: () => toast("Changed. Try it again.", "success"),
    });
    return true;
  }

  /**
   * Reads what a form starts from, then lets `ask` open it: unless Settings was closed by then, or another
   * form was asked for.
   * @param {Command} request
   * @param {Then} ask
   * @param {(ended: Ended, cx: Context) => boolean} [refused]
   */
  load(cx, request, ask, refused) {
    const own = (this.formGen += 1);
    this.do(cx, request, (data, cx) => own === this.formGen && ask(data, cx), refused ? (ended, cx) => own === this.formGen && refused(ended, cx) : undefined, true);
  }

  /**
   * Sends some commands in turn until one is refused, and has Undo be of the last change among them. One that is in
   * no history, or that the user is asked about first, leaves nothing to undo: what there is was done before it.
   * @param {Command[]} requests
   */
  async send(cx, requests, reads = false) {
    const changes = !reads && !requests.every((request) => looks(request));
    this.sending += Number(changes);
    if (changes) cx.notify();
    /** @type {Ended} */
    let ended = { end: "done" };
    /** @type {object[]} */
    const replies = [];
    for (const request of requests) {
      ended = await ask(request);
      if (ended.end === "ok") replies.push(ended.reply);
      if (!reads && !looks(request) && went(ended)) this.lastChange = ended.end === "ok" && "change" in ended.reply ? ended.reply.change : "";
      if (!went(ended)) break;
    }
    this.sending -= Number(changes);
    cx.notify();
    return Object.assign(ended, { replies });
  }

  /**
   * Changes a tool in all of its places: they are all read again first, and nothing is sent unless it is still what
   * was on screen. What is said then is that nothing was done.
   * @param {string} tool
   * @param {() => Command | undefined} plan what to send, by what is known then; nothing when that is not enough
   */
  sweep(cx, tool, plan) {
    const asked = plan();
    if (!asked || held(this)) return;
    // The same write can mask a different comparison, e.g. a hidden project
    // inheriting the default, or a setup now making the same choice.
    const snapshot = () => {
      const byPlace = this.kit?.cells?.get(tool);
      const places = new Map(this.allPlaces().map(({ id, name }) => [id, { name, value: JSON.stringify(byPlace?.get(id)) }]));
      const row = this.kit?.byId.get(tool);
      places.set("default", { name: "Default", value: JSON.stringify([row?.on, row?.why, row?.everywhere]) });
      return places;
    };
    const before = snapshot();
    const { openGen } = this;
    const reading = this.refresh();
    cx.notify();
    cx.spawn(async (cx) => {
      await reading;
      const now = openGen === this.openGen ? plan() : undefined;
      const after = snapshot();
      const moved = [...new Set([...before.keys(), ...after.keys()])].filter((id) => before.get(id)?.value !== after.get(id)?.value);
      const same = now && JSON.stringify(now) === JSON.stringify(asked);
      if (!moved.length && same && !held(this)) return this.do(cx, now);
      if (moved.length && same) {
        const names = moved.slice(0, 3).map((id) => (after.get(id) ?? before.get(id)).name);
        return toast(`Nothing was changed. Look again at ${names.join(", ")}${moved.length > 3 ? ` and ${moved.length - 3} more` : ""}.`, "warning");
      }
      toast("Nothing was changed: where it is on is not as it was shown, or could not be read. Look again.", "warning");
    });
  }

  /** Puts what the core has in the controls of the page on screen: in those it changed for, or in all of them. */
  sync(s, all = false) {
    const views = viewsOf(s);
    const moved = (key, value) => this.synced[key] !== value && ((this.synced[key] = value), true);
    for (const [key, [page, value, options]] of Object.entries(DROPDOWNS)) {
      if (page !== this.page) continue;
      const [state, own, offered] = [this.selects[key], value(views), options(views)];
      const others = moved(`${key} options`, JSON.stringify(offered));
      if (others) state.set_options(offered.map(([value, label]) => ({ value, label })));
      if (moved(key, own) || others || all) state.set_value(own);
    }
    for (const [key, [page, , value]] of Object.entries(EDITS)) {
      if (page !== this.page) continue;
      const own = String(value(views) ?? "");
      if (moved(key, own) || all) this.edits[key].set_value(own);
    }
  }

  /** Reads again what the store does not have, for the page that shows it. What it gives back ends when the tools are read. */
  refresh(opens = false) {
    if (!this.up || !this.shell.is_open()) return;
    const { page, project } = this;
    let tools;
    const part = page === "tools" ? this.tab : -1;
    if (page === "library" || part === SKILLS || (part === SETUPS && project) || (this.ofProject && this.placeAt(project))) {
      this.fresh = false;
      const compare = page === "library";
      tools = this.read({ type: "library.tools", place: toPlace(project), ...(compare && { compare }) }, (reply) => {
        this.projectTools = { ...gathered(reply), project };
        this.fresh = (compare ? this.projectTools.cells : reply.tools) !== undefined;
      });
    }
    if (page === "instructions") this.read({ type: "library.instructions" }, (instructions) => (this.instructions = instructions));
    if (page === "instructions" || part === SKILLS) this.read({ type: "library.adoptions" }, (adoptions) => (this.adoptions = adoptions));
    if (part === SUBAGENTS) this.read({ type: "agent.profile.list" }, (templates) => (this.templates = templates));
    if (page === "safety") {
      this.read({ type: "grant.list" }, (access) => (this.access = access));
      this.read({ type: "ledger.list" }, (history) => (this.history = history));
    }
    if (opens || page === "harnesses") this.read({ type: "agent.rule.list" }, (rules) => (this.rules = rules)); // (the list of pages says how many wait)
    if (page === "layout") this.perf = measured();
    return tools;
  }

  /**
   * What is read when it opens is asked for in a selector, which has no `cx` to notify. The number of reads is
   * watched instead, and the store told to look. An answer is kept if it is the last that was asked for.
   * @param {Command} request
   * @param {(data: object) => unknown} keep
   */
  async read(request, keep) {
    if (!this.views.actions || this.views.offline) return;
    const { type } = request;
    const own = (this.readGen[type] = (this.readGen[type] ?? 0) + 1);
    const { openGen } = this;
    const ended = await ask(request);
    if (own !== this.readGen[type] || openGen !== this.openGen || !this.shell.is_open()) return;
    keep(ended.end === "ok" ? ended.reply : { error: whyNot(ended) || "The core did not answer" });
    this.reads += 1;
    setUi({});
  }

  offerScopes(s) {
    const projects = this.localProjects(s.views.projects).map(({ id, name }) => ({ value: String(id), label: name }));
    const options = [LIBRARY, ...projects];
    const chosen = this.scope.value();
    this.scope.set_options(options);
    this.scope.set_value(options.some(({ value }) => value === chosen) ? chosen : LIBRARY.value); // one that is gone is nobody's any more
  }

  // ---- a code to pair a browser with ----

  /** Shows a code for as long as the core takes it. */
  pair(cx, { code, address, until }) {
    this.set(cx, { pairing: { code, address, ends: until, known: (this.views.settings?.web.browsers ?? []).map(({ device }) => device) } });
    this.paired(); // (it may be over before it is here)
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

  /** Drops the code once it was used, or web access is off, or the core has another or none (`web.pairing`): nobody can pair with it then. */
  paired() {
    const web = this.views.settings?.web;
    const added = web?.browsers.find(({ device }) => !this.pairing.known.includes(device));
    if (added) this.pairing = { over: `${added.name || "A browser"} is paired. The code cannot be used again.` };
    else if (web && !(web.on && web.listening)) this.pairing = { over: "Web access is off, so the code no longer works." };
    else if (web?.pairing !== this.pairing.ends) this.pairing = { over: "The code no longer works. Show a new one." };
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
      if (kind === "choice") /** @type {import("deckhand-ui").SelectState} */ (state).set_options(options.map(([own, label]) => ({ value: own, label })));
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
    if (!form || this.busy || held(this) || this.missing()) return;
    const values = this.values();
    const requests = [form.run(values)].flat();
    if (!requests.every(({ type }) => able(this, type))) return;
    this.set(cx, { busy: true, problem: "" });
    cx.spawn(async (cx) => {
      const ended = await this.send(cx, requests);
      if (this.form !== form) {
        if (!went(ended) && ended.replies?.length) {
          form.then?.(ended.replies.at(-1), cx, ended.replies);
          this.refresh();
        }
        return went(ended) || this.tell(cx, ended, false);
      }
      this.busy = false;
      // what comes back is about what was sent: what was typed since stays, and is not what is wrong
      const same = shallow(values, this.values());
      if (went(ended)) {
        const reply = ended.end === "ok" ? ended.reply : {};
        form.saved?.(values, reply);
        if (same) {
          this.dialog.commit();
          form.then?.(reply, cx, ended.replies); // (it may open something else, or leave)
        }
        this.refresh();
      } else {
        if (ended.replies?.length) {
          form.then?.(ended.replies.at(-1), cx, ended.replies);
          this.refresh();
        }
        if (same) {
          this.problem = form.refused?.(ended, cx) || whyNot(ended);
          this.offer(cx, ended);
        } else this.tell(cx, ended);
      }
      cx.notify();
    });
  }

  /** Asks before what cannot be taken back, or what widens what agents may do. Not for what the core asks about itself. @param {Question} question */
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

  field({ key, label, hint = "", kind = "text", options = [], state, folder = false }) {
    const { form } = this;
    const control =
      kind === "many" ? this.ticks({ key, options, state }) :
      kind === "choice" ? Select.new(state).label(label).size("lg").on_change((_, cx) => void this.typed(cx)) : kind === "area" ? CodeEditor.new(state).label(label).height(300) : Input.new(state).label(label).size("lg");
    return Stack.new()
      .spacing("xs")
      .child(Text.new(label).weight("medium"))
      .child(folder ? Row.new().spacing("sm").child(control.flex_1().min_w_0()).child(browseButton(`browse-${key}`, (path) => this.form === form && state.set_value(path))) : control)
      .when(hint !== "", (it) => it.child(Text.new(hint).size("sm").ink("muted").wrap()));
  }

  overlays() {
    const { form, question } = this;
    const missing = form ? this.missing() : "";
    const denied = Boolean(form && missing === "" && ![form.run(this.values())].flat().every(({ type }) => able(this, type)));
    const warning = form?.warn?.(this.values()) ?? "";
    // The footer stays in view when the user scrolls a long form. Keep long core errors scrollable.
    const longError = this.problem.length > 100;
    const feedback = longError ? "See the error above the fields." : this.problem || (missing && this.changed() ? missing : "");
    const summary = feedback ? "" : form?.summary?.(this.values());
    return [
      form &&
        FormModal.new(this.dialog, form.title)
          .when(Boolean(form.description), (it) => it.description(form.description))
          .width(560)
          .submit_label(form.submit)
          .submit_disabled(missing !== "" || denied || held(this))
          .submitting(this.busy)
          .on_submit((cx) => void this.submit(cx))
          .on_close((_, cx) => void this.set(cx, { form: null, problem: "", busy: false, formGen: this.formGen + 1 }))
          .when(warning !== "", (it) => it.child(Text.new(warning).size("sm").ink("warning").wrap()))
          .when(longError, (it) => it.child(Text.new(this.problem).ink("danger").wrap()))
          .children(this.asked().map((field) => this.field(field)))
          .when(Boolean(feedback || summary), (it) => it.footer_action(Text.new(feedback || summary).size("sm").ink(feedback ? "danger" : "muted").wrap().flex_1().min_w_0())),
      question &&
        ConfirmModal.new(this.sure, question.title, question.message)
          .confirm_label(question.label)
          .danger()
          .on_confirm((cx) => {
            if (this.question !== question || ![question.command].flat().every(({ type }) => able(this, type))) return;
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
    const all = page === "project_tools" ? this.allPlaces() : this.localProjects();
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
    return railRow({ icon, name: label, selected: page === this.page, go: (cx) => this.show(page, cx) }, waits > 0 && Badge.new(String(waits)).tone("warning"));
  }

  /** How many things on a page wait for the user. */
  waiting(page) {
    if (page === "harnesses") return (this.rules?.rules ?? []).filter(({ pending }) => pending).length;
    const { update } = this.views.status ?? {};
    return page === "alerts" && ["available", "ready"].includes(update?.state) && !update.later ? 1 : 0;
  }

  found() {
    return search(index(), this.search.value());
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
    const project = this.projectOf(this.planTarget.id);
    return project ? `Project · ${project.name || project.id} only` : "Select a project to edit its settings";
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
        undo && button("undo", "Undo last change", (cx) => this.undo(cx), { variant: "subtle", icon: "undo-2", disabled: !this.may("ledger.undo") }),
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
    this.do(cx, { type: "ledger.undo", what: { kind: "change", change: /** @type {import("../../lib/protocol.gen.js").ChangeId} */ (this.lastChange) } }, (/** @type {Partial<import("../../lib/protocol.gen.js").UndoReply>} */ { undone }) =>
      // (done without a reply: it was undone already, or while the link was lost)
      undone?.length === 0 ? toast("Nothing was undone: it was changed again since.", "warning") : toast("Undone", "success"),
    );
  }
}
