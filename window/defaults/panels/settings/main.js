// Settings: six pages over the window, open while `ui.settings_open` is true or the core has its focus on
// `settings` or a part of it. Every change is a command of the core's; what is shown is what the core then
// says. Closed, it watches nothing but whether to open.
//
// The pages are in their own files. Here is what they share: the states of the controls, which are each
// made once and drawn in one place, one form and one question for all of them, and how a command is sent.

import { View, div } from "gpui-kit";
import {
  ConfirmModal, FormModal, InlineEditState, Input, InputState, OverlayState, Select, SelectState, SettingsShell, Stack, Text, TextArea, TextAreaState,
} from "deckhand-ui";
import { command, setUi, store, toast, watch } from "deckhand";
import { alerts } from "./alerts.js";
import { appearance } from "./appearance.js";
import { harnesses } from "./harnesses.js";
import { HARNESSES, LIMITS, PAGES, PAGE_OF, elsewhere, finds, focused, isOpen, pageOf, placeOf, tabOf, targetOf, titled } from "./model.js";
import { button, present } from "./parts.js";
import { safety } from "./safety.js";
import { tools } from "./tools.js";
import { web } from "./web.js";

/** @typedef {import("deckhand").Command} Command */
/** @typedef {{ key: string, label: string, hint?: string, value?: string, kind?: "text" | "choice" | "area", options?: string[][], optional?: boolean }} Field */
/** @typedef {{ title: string, description?: string, submit: string, fields: Field[], run: (values: Record<string, string>) => Command | Command[], check?: (values: Record<string, string>) => string, then?: (data: any, cx: any) => void }} Form */
/** @typedef {{ title: string, message: string, label: string, command: Command, then?: (data: any, cx: any) => void }} Question */

const DRAW = { appearance, harnesses, tools, safety, web, alerts };
const SCOPE = {
  appearance: "On this Mac, for every project.",
  harnesses: "On this Mac, for every project. A project can have its own choices.",
  tools: "The library is for every project. Choose a project to see and set its own.",
  safety: "On this Mac. Only you can change these, never an agent.",
  web: "Who can reach this Mac, and what it can reach.",
  alerts: "On this Mac.",
};

const SOUNDS = ["finished", "waiting", "errors", "jobs"];
const WIDTHS = [240, 280, 320, 400, 480, 560];
const RETENTION = [30, 90, 365, 0];
const LOOKS = [["standard", "Standard"], ["deckhand", "Deckhand Signature"], ["ghostty", "Ghostty"], ["warm", "Warm"]];

/** `[value, label]` rows, with the value that is set when they do not have it. */
const withValue = (options, value, label = titled) => (value === "" || options.some(([own]) => own === value) ? options : [...options, [value, label(value)]]);

const settingOf = (s, id) => s.settings?.items?.find((item) => item.id === id);
const lookOf = (s) => s.settings?.theme ?? "";
const daysOf = (s) => String(s.settings?.memory_fts_retention ?? "");
const widthOf = (s) => String(Math.round(s.status?.right_width ?? 0) || "");
const modelOf = (s) => settingOf(s, "atlas_model")?.value ?? "";

/** The dropdowns that show a value of the core's: which it is, and what they offer. @type {Record<string, [(s: any) => string, (s: any) => string[][]]>} */
const DROPDOWNS = {
  look: [lookOf, (s) => withValue([...LOOKS, ...(s.settings?.looks ?? []).filter((look) => !LOOKS.some(([id]) => id === look.id)).map((look) => [look.id, look.name])], lookOf(s))],
  width: [widthOf, (s) => withValue(WIDTHS.map((width) => [String(width), `${width} px`]), widthOf(s), (width) => `${width} px`)],
  model: [modelOf, (s) => withValue([["", "pi's own default"], ...(s.settings?.choices?.models ?? []).map((model) => [model.id, model.id])], modelOf(s), String)],
  retention: [daysOf, (s) => withValue(RETENTION.map((days) => [String(days), days ? `${days} days` : "Unlimited"]), daysOf(s), (days) => `${days} days`)],
  ...Object.fromEntries(
    SOUNDS.map((kind) => [
      `sound_${kind}`,
      [(s) => s.settings?.notifications?.find((one) => one.kind === kind)?.sound ?? "", (s) => (s.settings?.choices?.sound ?? ["none"]).map((sound) => [sound, titled(sound)])],
    ]),
  ),
};

/** The values that are edited in place: their label, and what they are now. @type {Record<string, [string, (s: any) => any]>} */
const EDITS = {
  agent_name: ["Atlas's name", (s) => s.settings?.agent_name],
  pi_path: ["pi for jobs", (s) => s.settings?.pi_path],
  web_listen: ["Address", (s) => s.settings?.web_listen],
  ...Object.fromEntries(Object.entries(LIMITS).map(([id, [label]]) => [id, [label, (s) => s.settings?.job_limits?.[id]]])),
};

const LIBRARY = { value: "0", label: "Library (every project)" };

export default class Settings extends View {
  init(_, cx) {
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

    this.page = PAGES[0][0];
    this.search = InputState.new("Search settings");
    this.search.on("change", (_, cx) => cx.notify());
    this.search.on("submit", (_, cx) => this.jump(cx));
    this.jumps = 0;
    this.harness = "";
    this.tab = 0; // of the tools
    this.unfolded = ""; // the one thing that shows its details
    this.pairing = null;
    this.verified = null;
    this.checked = "";
    /** The catalog as it was last read, and the project it is of. */
    this.listed = { project: -1, catalog: null };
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
    this.edits = Object.fromEntries(Object.entries(EDITS).map(([key, [label]]) => [key, InlineEditState.new(label, "")]));
    this.spare = InlineEditState.new("", ""); // never drawn: see `drop`
    /** @type {Record<string, string>} */
    this.synced = {};
    /** @type {any} */
    this.form = null;
    /** @type {Question} */
    this.question = null;
    this.problem = "";
    this.busy = false;
    this.fields = {
      text: Array.from({ length: 6 }, () => InputState.new()),
      choice: Array.from({ length: 3 }, () => SelectState.new([], [])),
      area: [TextAreaState.new()],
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

  /** The project the tools are shown for; 0 is the library. */
  get project() {
    return Number(this.scope.value() || 0);
  }

  /** What was last read of the tools; `null` while that is another project's. */
  get catalog() {
    return this.listed.project === this.project ? this.listed.catalog : null;
  }

  /** The project whose instructions come with the shared ones; its id is 0 when there is none. */
  get planTarget() {
    const { id = 0, label = "" } = this.focusProject.value ?? {};
    return { id, name: label };
  }

  /** A tool of the catalog, as it was last read. */
  tool(id) {
    return this.catalog?.tools?.find((tool) => tool.resolution.id === id);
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
    if (now.focused && !asked && this.pointed === "") return this.up ? `${this.page}:${this.harness}:${this.tab}` : ""; // it was closed here, and the core has yet to hear
    this.place = now;
    if (asked || (now.focused && (now.widget !== was.widget || now.target !== was.target))) this.enter(s);
    else if (this.up && elsewhere(was, now, this.pointed === "settings")) this.drop();
    if (!this.up) return "";
    if (now.settings !== was.settings || now.status !== was.status) this.sync(s);
    if (now.projects !== was.projects) {
      const { project } = this;
      this.offerScopes(s);
      if (project !== this.project) this.refresh(); // it is gone: the library's are shown
    }
    if (this.planFor !== this.planTarget.id) Object.assign(this, { planFor: this.planTarget.id, planned: null, planGen: this.planGen + 1 });
    return `${this.page}:${this.harness}:${this.tab}`;
  }

  /** Opens it, or goes to what the core points at now. */
  enter(s) {
    const [opens, page] = [!this.up, this.page];
    this.visit(targetOf(s));
    if (opens) {
      this.up = true;
      this.openGen += 1;
      this.sync(s, true);
      this.offerScopes(s);
      this.shell.open();
      // the core gathers what the pages show (models, skills, plugins, subagents) only while it has its focus here
      if ((this.pointed ?? (focused(s) ? "settings" : "")) === "") this.point("settings");
    }
    if (opens || page !== this.page) this.refresh();
  }

  /** Closes it whatever is typed in it: the window goes elsewhere, and no question about it may stay over that. */
  drop() {
    if (!this.ended()) return;
    this.dialog.set_dirty(false);
    this.dialog.close();
    this.sure.close();
    if (!this.shell.commit()) {
      // A row is still being edited, which holds the page open. Only one row can be: another ends it.
      this.spare.edit();
      this.shell.commit();
    }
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
    Object.assign(this, { pairing: null, granting: null, planned: null, unfolded: "", form: null, question: null });
    this.search.set_value("");
    const now = store.getState();
    if (now.ui?.settings_open) setUi({ settings_open: false });
    const otherFocus = Boolean(now.navigation?.focus_widget) && !focused(now);
    if (!otherFocus && (this.pointed ?? (focused(now) ? "settings" : "")) !== "") this.point("");
    else if (otherFocus && this.pointed === "settings") this.pointed = undefined;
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

  /** Opens the page of a setting the core points at. */
  visit(target) {
    this.page = pageOf(target) ?? this.page;
    const harness = target.split("_")[0];
    if (target && this.page === "tools") this.tab = tabOf(target);
    if (this.page === "harnesses" && HARNESSES[harness]) this.harness = harness;
  }

  show(page, cx) {
    Object.assign(this, { page, unfolded: "" });
    this.refresh();
    cx.notify();
  }

  set(cx, fields) {
    Object.assign(this, fields);
    cx.notify();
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
   */
  do(cx, requests, then) {
    const { openGen } = this;
    cx.spawn(async (cx) => {
      let result;
      for (const request of [requests].flat()) {
        result = await command(request);
        if (!result.ok) break;
      }
      if (!result.ok && !result.needs_confirmation) toast(result.error || "The core refused it", "danger");
      if (openGen !== this.openGen || !this.shell.is_open()) return;
      if (result.ok) then?.(result.data ?? {}, cx);
      else this.sync(store.getState(), true);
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

  /** Puts what the core has in the controls that hold a value themselves: in those it changed for, or in all. */
  sync(s, all = false) {
    const moved = (key, value) => this.synced[key] !== value && ((this.synced[key] = value), true);
    for (const [key, [value, options]] of Object.entries(DROPDOWNS)) {
      const [state, own, offered] = [this.selects[key], value(s), options(s)];
      const others = moved(`${key} options`, JSON.stringify(offered));
      if (others) state.set_options(offered.map(([value, label]) => ({ value, label })));
      if (moved(key, own) || others || all) state.set_value(own);
    }
    for (const [key, [, value]] of Object.entries(EDITS)) {
      const own = String(value(s) ?? "");
      if (moved(key, own) || all) this.edits[key].set_value(own);
    }
  }

  /** Reads again what the store does not have, for the page that shows it. */
  refresh() {
    if (!this.shell.is_open()) return;
    if (this.page === "tools") {
      const project = this.project;
      this.read({ type: "catalog_list", project_id: project }, (catalog) => (this.listed = { project, catalog }));
      if (this.manages) this.read({ type: "adoption_list" }, (backups) => (this.backups = backups));
    } else if (this.page === "safety") this.read({ type: "grant_list" }, (access) => (this.access = access));
  }

  /**
   * What is read when it opens is asked for in a selector, which has no `cx` to notify. The number of reads is
   * watched instead, and the store told to look. An answer is kept if it is the last that was asked for.
   * @param {Command} request
   */
  async read(request, keep) {
    const { type } = request;
    const own = (this.readGen[type] = (this.readGen[type] ?? 0) + 1);
    const { openGen } = this;
    const result = await command(request);
    if (own !== this.readGen[type] || openGen !== this.openGen || !this.shell.is_open()) return;
    keep(result.ok ? result.data : { error: result.error || "The core did not answer" });
    this.reads += 1;
    setUi({});
  }

  offerScopes(s) {
    const options = [LIBRARY, ...this.localProjects(s.workspaces?.items).map((project) => ({ value: String(project.id), label: project.label || project.name }))];
    const chosen = this.scope.value();
    this.scope.set_options(options);
    this.scope.set_value(options.some(({ value }) => value === chosen) ? chosen : LIBRARY.value);
  }

  // ---- the form and the question ----

  /** @param {Form} form */
  ask(cx, form) {
    if (!this.shell.is_open()) return; // it would be over the window, with nothing drawn to close it by
    this.formGen += 1;
    const free = { text: [...this.fields.text], choice: [...this.fields.choice], area: [...this.fields.area] };
    const fields = form.fields.map((field) => ({ value: "", kind: "text", ...field, state: free[field.kind ?? "text"].shift() }));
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

  /** Why the form cannot be sent as it is; "" when it can. */
  missing() {
    const values = this.values();
    const empty = this.form.fields.find(({ key, optional }) => !optional && !values[key]);
    return empty ? `${empty.label} is needed.` : (this.form.check?.(values) ?? "");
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

  field({ label, hint, kind, state }) {
    const control =
      kind === "choice" ? Select.new(state).label(label).size("lg").on_change((_, cx) => this.typed(cx)) : kind === "area" ? TextArea.new(state).label(label).height(160) : Input.new(state).label(label).size("lg");
    return Stack.new()
      .spacing("xs")
      .child(Text.new(label).weight("medium"))
      .child(control)
      .when(Boolean(hint), (it) => it.child(Text.new(hint).size("sm").ink("muted").wrap()));
  }

  overlays() {
    const { form, question } = this;
    const missing = form ? this.missing() : "";
    return [
      form &&
        FormModal.new(this.dialog, form.title)
          .when(Boolean(form.description), (it) => it.description(form.description))
          .width(560)
          .submit_label(form.submit)
          .submit_disabled(missing !== "")
          .submitting(this.busy)
          .on_submit((cx) => this.submit(cx))
          .on_close((_, cx) => this.set(cx, { form: null, problem: "", busy: false, formGen: this.formGen + 1 }))
          .children(form.fields.map((field) => this.field(field)))
          .when(missing !== "" && this.changed(), (it) => it.child(Text.new(missing).size("sm").ink("muted").wrap()))
          .when(this.problem !== "", (it) => it.child(Text.new(this.problem).ink("danger").wrap())),
      question &&
        ConfirmModal.new(this.sure, question.title, question.message)
          .confirm_label(question.label)
          .danger()
          .on_confirm((cx) => this.do(cx, question.command, question.then)),
    ].filter(Boolean);
  }

  /** The pages with the words that find them: the settings on each, as the core's registry has them. */
  pages() {
    const words = Object.fromEntries(PAGES.map(([id, , , own]) => [id, [own]]));
    for (const { id, label, keywords } of this.s.items ?? []) words[PAGE_OF[id]]?.push(label, keywords);
    return PAGES.map(([id, label, icon]) => [id, label, icon, words[id].filter(Boolean).join(" ")]);
  }

  render() {
    if (!this.shell.is_open()) return div().hidden();
    const undo = this.s.undo?.change_id > 0;
    return Stack.new()
      .child(
        FormModal.new(this.shell, "Settings")
          .width(1120)
          .submit_label("Done")
          .on_submit((cx) => this.done(cx))
          .on_close(() => this.closed())
          .child(
            Stack.new()
              .h(640)
              .child(
                SettingsShell.new("settings", this.pages(), this.page, this.search)
                  .scope(SCOPE[this.page])
                  .on_select((page, cx) => this.show(page, cx))
                  .when(undo && this.page !== "safety", (it) => it.action(button("undo", "Undo last change", (cx) => this.undo(cx), { variant: "ghost" })))
                  .children(present(DRAW[this.page](this))),
              ),
          ),
      )
      .children(this.overlays());
  }

  /**
   * Done closes it, and so does Enter, but for one in the search with something typed. The form is told of
   * both alike and the search of its Enter only after, though before anything else runs: so wait for that.
   */
  done(cx) {
    if (!this.search.value().trim()) return this.shell.commit();
    const { jumps, openGen } = this;
    cx.spawn(async (cx) => {
      await cx.sleep(0);
      if (jumps === this.jumps && openGen === this.openGen) this.shell.commit();
    });
  }

  /** Enter in the search goes to the first page it leaves in the list. */
  jump(cx) {
    const query = this.search.value();
    if (!query.trim()) return;
    this.jumps += 1;
    const found = this.pages().find(([, label, , words]) => finds(query, label, words));
    this.search.set_value("");
    if (found) this.show(found[0], cx);
  }

  undo(cx) {
    this.do(cx, { type: "ledger_undo", change_id: this.s.undo.change_id }, () => toast("Undone", "success"));
  }
}
