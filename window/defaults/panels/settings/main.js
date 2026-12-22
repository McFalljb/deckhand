// Settings: six pages over the window, open while `ui.settings_open` is true or the core has its focus on
// `settings`. Every change is a command of the core's; what is shown is what the core then says.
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
import { HARNESSES, LIMITS, PAGES, PAGE_OF, focused, isOpen, pageOf, tabOf, titled } from "./model.js";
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

/** The setting the core points at. */
const targetOf = (s) => (focused(s) ? s.navigation.focus_target : undefined);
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
    // drawn again when any of these changes
    this.opened = watch(isOpen);
    this.target = watch(targetOf);
    this.reads = 0;
    this.seen = watch(() => this.reads);
    this.settings = watch((s) => s.settings);
    this.status = watch((s) => s.status);
    this.projects = watch((s) => s.workspaces?.items);
    this.selected = watch((s) => s.workspaces?.selected);
    this.mods = watch((s) => s.atlas?.mods);
    this.log = watch((s) => s.atlas?.log);

    this.page = PAGES[0][0];
    this.search = InputState.new("Search settings");
    this.search.on("change", (_, cx) => cx.notify());
    this.harness = "";
    this.tab = 0; // of the tools
    this.unfolded = ""; // the one thing that shows its details
    this.pairing = null;
    this.verified = null;
    this.checked = "";
    this.catalog = null;
    this.backups = null;
    this.access = null;
    this.granting = null;
    this.caller = "control";

    const now = store.getState();
    this.selects = {};
    for (const [key, [value, options]] of Object.entries(DROPDOWNS)) {
      const list = options(now);
      const state = SelectState.new(list.map(([own]) => own), list.map(([, label]) => label), value(now));
      this.selects[key] = state;
      store.subscribeWithSelector((s) => JSON.stringify(options(s)), (text) => {
        state.set_options(JSON.parse(text).map(([own, label]) => ({ value: own, label })));
        state.set_value(value(store.getState()));
      });
      store.subscribeWithSelector(value, (set) => state.set_value(set));
    }
    this.scope = SelectState.new([LIBRARY.value], [LIBRARY.label], LIBRARY.value);
    this.offerScopes();
    store.subscribeWithSelector((s) => s.workspaces?.items, () => this.offerScopes());
    this.edits = {};
    for (const [key, [label, value]] of Object.entries(EDITS)) {
      const text = (s) => String(value(s) ?? "");
      this.edits[key] = InlineEditState.new(label, text(now));
      store.subscribeWithSelector(text, (set) => this.edits[key].set_value(set));
    }

    // the overlays: the page itself, and over it one form and one question, for whoever needs them
    this.shell = OverlayState.new("modal");
    this.dialog = OverlayState.new("modal");
    this.sure = OverlayState.new("modal");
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

    // Either of the two opens it, also while the other still says so; it closes when neither does.
    store.subscribeWithSelector((s) => s.ui?.settings_open === true, (on) => this.follow(on));
    store.subscribeWithSelector(focused, (on) => this.follow(on));
    store.subscribeWithSelector(targetOf, (target) => {
      if (target) this.visit(target);
      this.refresh();
    });
    if (isOpen(now)) this.follow(true);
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

  /** A tool of the catalog, as it was last read. */
  tool(id) {
    return this.catalog?.tools?.find((tool) => tool.resolution.id === id);
  }

  localProjects() {
    return (this.projects.value ?? []).filter((project) => project.id && !project.machine && !project.missing && project.group !== "chats");
  }

  // ---- open and closed ----

  follow(on) {
    if (on) {
      const target = targetOf(store.getState());
      if (target) this.visit(target);
      this.shell.open();
      this.refresh();
    } else if (!isOpen(store.getState())) {
      // what was being typed goes with it: nothing may stay over the window
      this.dialog.set_dirty(false);
      this.dialog.close();
      this.sure.close();
      this.shell.close();
    }
  }

  /** It was closed here: say so to whoever had it open. */
  closed(cx) {
    this.pairing = null;
    this.granting = null;
    this.unfolded = "";
    this.search.set_value("");
    setUi({ settings_open: false });
    if (focused(store.getState())) this.do(cx, { type: "set_focus", widget: "" });
  }

  /** For what is done elsewhere in the window. */
  leave() {
    this.shell.close();
  }

  /** Opens the page of a setting the core points at. */
  visit(target) {
    this.page = pageOf(target) ?? this.page;
    const harness = target.split("_")[0];
    if (this.page === "tools") this.tab = tabOf(target);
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
   * window itself: a control then goes back to what is set until the answer.
   * @param {Command | Command[]} requests one, or some to do in turn until one is refused
   * @param {(data: any, cx: any) => void} [then]
   */
  do(cx, requests, then) {
    cx.spawn(async (cx) => {
      let result;
      for (const request of [requests].flat()) {
        result = await command(request);
        if (!result.ok) break;
      }
      if (result.ok) then?.(result.data ?? {}, cx);
      else this.refused(result);
      this.refresh();
      cx.notify();
    });
  }

  refused(result) {
    if (!result.needs_confirmation) toast(result.error || "The core refused it", "danger");
    const now = store.getState();
    for (const [key, [value]] of Object.entries(DROPDOWNS)) this.selects[key].set_value(value(now));
    for (const [key, [, value]] of Object.entries(EDITS)) this.edits[key].set_value(String(value(now) ?? ""));
  }

  /** Reads again what the store does not have, for the page that shows it. */
  refresh() {
    if (!isOpen(store.getState())) return;
    if (this.page === "tools") {
      const project = this.project;
      this.read({ type: "catalog_list", project_id: project }, (catalog) => project === this.project && (this.catalog = catalog));
      if (this.manages) this.read({ type: "adoption_list" }, (backups) => (this.backups = backups));
    } else if (this.page === "safety") this.read({ type: "grant_list" }, (access) => (this.access = access));
  }

  /**
   * A listener of the store runs for no view, so `cx.notify()` after a command sent there draws nothing. The
   * number of reads is watched instead, and the store told to look.
   * @param {Command} request
   */
  async read(request, keep) {
    const result = await command(request);
    keep(result.ok ? result.data : { error: result.error || "The core did not answer" });
    this.reads += 1;
    setUi({});
  }

  offerScopes() {
    const options = [LIBRARY, ...this.localProjects().map((project) => ({ value: String(project.id), label: project.label || project.name }))];
    const chosen = this.scope.value();
    this.scope.set_options(options);
    this.scope.set_value(options.some(({ value }) => value === chosen) ? chosen : LIBRARY.value);
  }

  // ---- the form and the question ----

  /** @param {Form} form */
  ask(cx, form) {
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
          .on_close((_, cx) => this.set(cx, { form: null, problem: "", busy: false }))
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
          .on_close((_, cx) => this.closed(cx))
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

  /** Done, or Enter: with a search typed, Enter goes to the first page it leaves. */
  done(cx) {
    const query = this.search.value().trim().toLowerCase();
    const found = query && this.pages().find(([, label, , words]) => `${label} ${words}`.toLowerCase().includes(query));
    if (!query) return this.shell.commit();
    this.search.set_value("");
    if (found) this.show(found[0], cx);
  }

  undo(cx) {
    this.do(cx, { type: "ledger_undo", change_id: this.s.undo.change_id }, () => toast("Undone", "success"));
  }
}
