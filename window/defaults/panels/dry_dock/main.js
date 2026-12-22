// The Dry Docks: one session's workspace made of folders from several places. A dialog over the work
// with the docks there are and the templates, and beside them the form that makes one.
// `setUi({ dry_dock_open: true })` opens it, and so does the action `new_dry_dock`; closed, it draws nothing.

import { View } from "gpui-kit";
import {
  Badge, Button, Card, ConfirmModal, Divider, EmptyState, FormModal, Icon, IconButton, Input, InputState, OverlayState, Row, ScrollArea, SearchInput, Section, SegmentedControl, Stack, StatusPill, Text,
} from "deckhand-ui";
import { setUi, store, toast, watch } from "deckhand";
import { count, follow, inner, send } from "../sidebar/act.js";
import { matches, placesOf, projectRows, statusOf, titleOf } from "../sidebar/model.js";

// ---- what a dock can be made of (src/core/dry_dock.odin has the same rules) ----

/** The ways a folder gets into a dock: the core's names, and as they are read. */
export const METHODS = ["clone", "worktree", "copy", "symlink"];
export const METHOD_NAMES = ["Clone", "Worktree", "Copy", "Symlink"];

/** What each way means for the folder it comes from. */
export const EXPLAINED = {
  clone: "A separate Git repository with the committed files and history.",
  worktree: "A separate checkout. Its branches, commits and stashes are in the original repository.",
  copy: "A snapshot of the folder, without Git history or sign-in files.",
  symlink: "The original folder itself, not a copy: every edit reaches it.",
};

export const hasBranch = (method) => method === "clone" || method === "worktree";
/** Whether work in the dock reaches the original. */
export const isLive = (method) => method === "worktree" || method === "symlink";
export const methodName = (method) => METHOD_NAMES[METHODS.indexOf(method)] ?? method;

/** How many folders a dock can have. */
export const MOST = 32;

const badBranch = (branch) => branch.length > 200 || /^[-/]|[/.]$|\.lock$|\.\.|@\{|[\s~^:?*[\\]/.test(branch);

/** What is wrong with a folder of a dock that has `taken` aliases already; `""`: nothing. */
export function folderProblem({ alias, method, source, branch }, taken) {
  if (alias.length > 64) return "Shorten the name to 64 characters.";
  if (!/^[\w.-]+$/.test(alias)) return "Name it with letters, digits, . - _ and no spaces.";
  if (/^[.-]|\.\./.test(alias)) return "A name does not start with . or - or have .. in it.";
  if (taken.some((other) => other.toLowerCase() === alias.toLowerCase())) return `There is a folder ${alias} already.`;
  if (!source.startsWith("/")) return "Give the folder's full path, from / on.";
  if (hasBranch(method) && badBranch(branch)) return "Give a Git branch name without spaces, as feature/checkout.";
  return "";
}

/**
 * What is wrong with a whole setup: with its folders, in their order, and the first thing to put right.
 * @returns {{ hint: string, problems: string[] }}
 */
export function setupProblems(name, folders) {
  const problems = folders.map((folder, i) => folderProblem(folder, folders.slice(0, i).map((other) => other.alias)));
  const named = name === "" || /[<>/\\]/.test(name) ? "Name the dock, without slashes or angle brackets." : name.length > 120 ? "Shorten the dock's name to 120 characters." : "";
  return { hint: named || (folders.length === 0 ? "Add at least one folder." : problems.find(Boolean) || ""), problems };
}

/** A folder as the core's commands take it. */
export const resource = ({ alias, method, source, branch }) => ({ alias, method, source_path: source, ...(hasBranch(method) && branch ? { branch } : {}) });

/** A project's name as a folder's name. */
export const aliasOf = (name) => name.replace(/[^\w.-]+/g, "-").replace(/^[.-]+/, "").replace(/\.{2,}/g, ".").slice(0, 64) || "folder";

// ---- the dialog ----

/** How many projects are offered at once: a search finds the others. */
const OFFERED = 6;
/** Its size: the columns scroll apart, so the docks stay while the form is filled in. */
const [WIDTH, HEIGHT, LIST] = [940, 560, 400];

/** A field, with what helps or what is wrong under it. */
const field = (label, control, hint = "", problem = "") =>
  Stack.new()
    .spacing("xs")
    .child(Text.new(label).weight("medium"))
    .child(control)
    .when(problem !== "" || hint !== "", (it) => it.child(Text.new(problem || hint).size("sm").ink(problem ? "danger" : "muted").wrap()));

/** Whether the dialog is asked for: by a panel, or by the core's action. */
const isWanted = (s) => s.ui.dry_dock_open === true || s.navigation.focus_widget === "dry_dock";

const note = (text) => Text.new(text).size("sm").ink("muted");
const text = (state) => state.value().trim();

export default class DryDocks extends View {
  init() {
    this.modal = OverlayState.new("modal");
    this.question = OverlayState.new("modal"); // whether to leave a draft for `next`
    this.next = () => {};
    // while it is closed no change draws it. One with a draft stays open though it is not wanted any more
    const shown = (read) => (s) => (isWanted(s) || this.modal.is_open() ? read(s) : null);
    this.docks = follow(shown((s) => s.workspaces.docks), (docks) => this.arrived(docks ?? []));
    this.recipes = watch(shown((s) => s.workspaces.dock_recipes));
    this.items = watch(shown((s) => s.workspaces.items));
    this.allowed = watch(shown((s) => s.workspaces.allowed));
    this.sessions = watch(shown((s) => s.sessions.open));

    const wanted = follow(isWanted, (open) => (open ? this.modal.open() : this.unwanted()));
    if (wanted.value) this.modal.open();

    this.find = InputState.new("Find a dock or a folder");
    this.find.on("change", (_, cx) => cx.notify());
    this.name = InputState.new("Checkout redesign");
    this.description = InputState.new("What this setup is for");
    this.offer = InputState.new("Find a project");
    this.offer.on("change", (_, cx) => cx.notify());
    for (const state of [this.name, this.description]) state.on("change", (_, cx) => this.changed(cx));

    this.folders = []; // of the new dock
    this.made = 0; // how many fields were, so each has its own id
    this.recipe = null; // the template the new dock is from
    this.sending = false;
    this.asked = null; // the dock the core asks the user about, by name, and the docks there were
    this.opened = ""; // the dock whose folders are shown
    this.adding = null; // the folder that is added to that one
  }

  /** Changes fields of this view and draws it again. */
  set(cx, fields) {
    Object.assign(this, fields);
    cx.notify();
  }

  // ---- the new dock ----

  /** A folder's fields. `sent`: the dock and the name it was last sent with. */
  folder(cx, { alias = "", method = "clone", source = "", branch = "" } = {}) {
    const one = { id: ++this.made, method, sent: null, alias: InputState.new("Name in the dock", alias), source: InputState.new("/path/to/folder", source), branch: InputState.new("Branch (optional)", branch) };
    for (const state of [one.alias, one.source, one.branch]) state.on("change", (_, cx) => this.changed(cx));
    return one;
  }

  release(...folders) {
    for (const { alias, source, branch } of folders) for (const state of [alias, source, branch]) state.release();
  }

  /** Whether closing it would lose something. */
  drafted() {
    return text(this.name) !== "" || text(this.description) !== "" || this.folders.length > 0 || (this.adding !== null && text(this.adding.source) !== "");
  }

  changed(cx) {
    this.modal.set_dirty(this.drafted());
    cx.notify();
  }

  /**
   * Closes it and goes elsewhere. With a draft it asks first, and nothing is done until the answer.
   * The dialog's own question will not do: it does not say when the user keeps editing.
   */
  leave(cx, next) {
    if (this.drafted()) {
      this.next = next;
      this.question.open();
      cx.notify();
    } else {
      this.modal.dismiss();
      next();
    }
  }

  /** Nobody asks for it any more. A draft is not lost for that: the user says. */
  unwanted() {
    if (!this.modal.is_open() || this.question.is_open()) return;
    if (!this.drafted()) return this.modal.dismiss();
    this.next = () => {};
    this.question.open();
  }

  given = (folder) => ({ method: folder.method, alias: text(folder.alias), source: text(folder.source), branch: text(folder.branch) });

  addFolder(cx, given) {
    if (this.folders.length < MOST) this.folders.push(this.folder(cx, given));
    this.changed(cx);
  }

  dropFolder(cx, folder) {
    this.folders = this.folders.filter((one) => one !== folder);
    this.release(folder);
    this.changed(cx);
  }

  /** Starts the form from a template, or from a dock there is. */
  startFrom(cx, { name = "", description = "", resources = [] }, recipe = null) {
    this.reset();
    this.name.set_value(name);
    this.description.set_value(description);
    this.folders = resources.map((one) => this.folder(cx, one));
    this.recipe = recipe;
    this.changed(cx);
  }

  reset() {
    this.release(...this.folders, ...(this.adding ? [this.adding] : []));
    Object.assign(this, { folders: [], recipe: null, sending: false, asked: null, adding: null });
    for (const state of [this.name, this.description, this.offer]) state.set_value("");
  }

  create(cx) {
    const [name, folders] = [text(this.name), this.folders.map(this.given)];
    if (this.sending || setupProblems(name, folders).hint) return;
    const had = new Set((this.docks.value ?? []).map((dock) => dock.id));
    this.set(cx, { sending: true, asked: null });
    cx.spawn(async (cx) => {
      const from = (this.recipes.value ?? []).some((one) => one.id === this.recipe) ? { recipe_id: this.recipe } : {};
      const result = await send({ type: "dry_dock_create", name, resources: folders.map(resource), open: true, ...from });
      if (result.ok) return this.finish(name);
      // a dock that reaches originals is asked about first; the draft stays until it is there
      this.set(cx, { sending: false, asked: result.needs_confirmation ? { name, had } : null });
    });
  }

  /** The docks changed: the one, or the folder of one, that the user was asked about may be there now. */
  arrived(docks) {
    const { sent } = this.adding ?? {};
    if (sent && docks.some((dock) => dock.id === sent.dock && dock.resources?.some((one) => one.alias === sent.alias))) this.added(this.adding, sent.alias);
    if (this.asked && docks.some((dock) => dock.name === this.asked.name && !this.asked.had.has(dock.id))) this.finish(this.asked.name);
  }

  finish(name) {
    toast(`${name} is ready`, "success");
    void send({ type: "set_left_tab", tab: "sessions", keep_layout: true });
    this.question.dismiss();
    this.modal.dismiss();
  }

  closed(cx) {
    this.reset();
    this.find.set_value("");
    this.set(cx, { opened: "" });
    setUi({ dry_dock_open: false });
    if (store.getState().navigation.focus_widget === "dry_dock") void send({ type: "set_focus", widget: "" });
  }

  async saveTemplate(name, description, resources) {
    const { ok } = await send({ type: "dry_dock_recipe_save", name, description, resources });
    if (ok) toast(`Saved the template ${name}`, "success");
  }

  // ---- the docks there are ----

  /** A dock is a project like any other: opening it selects that, and shows its session if it has one. */
  open(cx, dock, session) {
    this.leave(cx, async () => {
      const { ok } = await send(dock.project > 0 ? { type: "select_project", project_id: dock.project } : { type: "add_project", folder_id: dock.id });
      if (!ok) return;
      if (session) await send({ type: "focus_session", session: session.id });
      else setUi({ new_menu_open: true });
    });
  }

  /** What a dock is up to, by its sessions. */
  status(dock, sessions) {
    if (!(dock.project > 0)) return StatusPill.new("neutral", "Not open");
    if (sessions.length === 0) return StatusPill.new("neutral", "No session");
    const [first] = [...sessions].sort((a, b) => (a.attention_rank ?? 4) - (b.attention_rank ?? 4));
    return StatusPill.new(...statusOf(first));
  }

  dockCard(dock) {
    const { id, name, resources = [] } = dock;
    const sessions = (this.sessions.value ?? []).filter((s) => dock.project > 0 && s.project === dock.project && !s.home);
    const opened = this.opened === id;
    const live = resources.some((one) => one.live_write);
    const [latest] = [...sessions].sort((a, b) => (b.shown_at ?? 0) - (a.shown_at ?? 0));
    const toggle = (cx) => {
      if (this.adding) this.release(this.adding);
      this.adding = null;
      this.opened = opened ? "" : id;
      this.changed(cx);
    };
    const head = Row.new()
      .spacing("sm")
      .inset("sm")
      .label(`${name}, ${count(resources.length, "folder")}`)
      .on_click((_, cx) => toggle(cx))
      .child(Icon.new(opened ? "chevron-down" : "chevron-right").size("sm").ink("muted"))
      .child(Icon.new("dry-dock").ink("accent"))
      .child(
        Stack.new()
          .flex_1()
          .min_w_0()
          .child(Text.new(name).weight("medium"))
          .child(note(resources.map((one) => one.alias).join(" / ") || "No folders").size("xs")),
      )
      .when(live, (row) => row.child(Badge.new("Live").tone("warning")))
      .child(this.status(dock, sessions))
      .child(Button.new(`open-${id}`).label("Open").size("sm").on_click(inner((cx) => this.open(cx, dock, latest))));
    return Card.new()
      .inset("none")
      .spacing("none")
      .child(head)
      .when(opened, (card) => card.child(this.dockDetail(dock, sessions, latest)));
  }

  dockDetail(dock, sessions, latest) {
    const { id, name, resources = [], root } = dock;
    const template = resources.map(resource);
    const whole = resources.length > 0 && resources.every((one) => one.source);
    const tool = (key, icon, label, act, off = false) => Button.new(`${key}-${id}`).label(label).icon(icon).size("sm").variant("ghost").disabled(off).on_click((_, cx) => act(cx));
    return Stack.new()
      .spacing("sm")
      .inset("md", "sm")
      .children(resources.map((one) => this.resourceRow(dock, one, latest)))
      .children(
        sessions.map((s) =>
          Row.new()
            .spacing("sm")
            .child(Icon.new("square-terminal").size("sm").ink("muted"))
            .child(Text.new(titleOf(s)).size("sm").flex_1())
            .child(StatusPill.new(...statusOf(s)))
            .child(Button.new(`stop-${id}-${s.id}`).label("Stop").size("sm").on_click(() => void send({ type: "close_session", session: s.id }))),
        ),
      )
      .child(
        Row.new()
          .flex_wrap()
          .spacing("xxs")
          .child(tool("add", "plus", "Add a folder", (cx) => this.set(cx, { adding: this.adding ?? this.folder(cx) }), this.adding !== null || resources.length >= MOST))
          .child(tool("duplicate", "copy", "Duplicate", (cx) => this.startFrom(cx, { name: `${name} copy`, resources }), !whole))
          .child(tool("template", "layout-dashboard", "Save as template", () => void this.saveTemplate(name, "", template), !whole))
          .child(tool("reveal", "folder-open", "Reveal", () => void send({ type: "reveal_in_finder", path: root }), !root)),
      )
      .when(this.adding !== null, (it) => it.child(this.addFields(dock)));
  }

  resourceRow(dock, { alias, method, branch, source, mount, live_write, live_write_warning }, latest) {
    return Stack.new()
      .spacing("xxs")
      .child(
        Row.new()
          .spacing("xs")
          .child(Icon.new(hasBranch(method) ? "worktree" : "folder").size("sm").ink("muted"))
          .child(Text.new(`${alias}/`).weight("medium").flex_none())
          .child(Badge.new(methodName(method)).tone(live_write ? "warning" : "neutral"))
          .child(Text.new(branch ?? "").size("sm").ink("secondary").mono().flex_1())
          .when(hasBranch(method) && !!mount && !!latest, (row) =>
            // the core merges nothing itself: a folder's changes are committed and taken over from there
            row.child(
              Button.new(`changes-${dock.id}-${alias}`)
                .label("Changes")
                .size("sm")
                .variant("ghost")
                .on_click((_, cx) =>
                  this.leave(cx, () => {
                    void send({ type: "changes_open", session: latest.id, path: mount });
                    void send({ type: "focus_session", session: latest.id });
                  }),
                ),
            ),
          )
          .child(
            Button.new(`remove-${dock.id}-${alias}`)
              .label(method === "symlink" ? "Unlink" : "Discard")
              .size("sm")
              .variant("ghost")
              .on_click(() => void send({ type: "dry_dock_remove_resource", dock_id: dock.id, alias })),
          ),
      )
      .when(!!source, (it) => it.child(note(source).size("xs").mono()))
      .when(!!live_write, (it) => it.child(Text.new(live_write_warning || EXPLAINED[method]).size("xs").ink("warning").wrap()));
  }

  /** A folder is in its dock: its draft goes, unless another is in its place or it is of another folder by now. */
  added(draft, alias) {
    if (this.adding !== draft || text(draft.alias) !== alias) return;
    this.release(draft);
    this.adding = null;
    this.modal.set_dirty(this.drafted());
  }

  /** One more folder for a dock there is. */
  addFields(dock) {
    const { id, resources = [] } = dock;
    const draft = this.adding;
    const given = this.given(draft);
    const problem = folderProblem(given, resources.map((one) => one.alias));
    const add = (_, cx) => {
      cx.spawn(async (cx) => {
        const { alias, method, source_path, branch } = resource(given);
        draft.sent = { dock: id, alias };
        const { ok, needs_confirmation } = await send({ type: "dry_dock_add_resource", dock_id: id, alias, method, source_path, ...(branch ? { branch } : {}) });
        if (ok) this.added(draft, alias);
        else if (!needs_confirmation) draft.sent = null; // else it is there once the user said yes
        cx.notify();
      });
    };
    return Stack.new()
      .spacing("sm")
      .child(this.fields(draft, given.alias || given.source ? problem : "", (cx) => {
        this.release(this.adding);
        this.adding = null;
        this.changed(cx);
      }))
      .child(Row.new().justify("end").child(Button.new(`add-folder-${id}`).label("Add folder").disabled(problem !== "").on_click(add)));
  }

  // ---- templates ----

  async forget(id) {
    const { ok } = await send({ type: "dry_dock_recipe_delete", id });
    if (ok && this.recipe === id) this.recipe = null;
  }

  recipeRow(recipe) {
    const { id, name, description, resources = [] } = recipe;
    return Row.new()
      .spacing("sm")
      .child(Icon.new("layout-dashboard").ink("muted"))
      .child(Stack.new().flex_1().min_w_0().child(Text.new(name).weight("medium")).child(note(description || resources.map((one) => one.alias).join(" / ")).size("xs")))
      .child(Button.new(`use-${id}`).label("Use").size("sm").on_click((_, cx) => this.startFrom(cx, recipe, id)))
      .child(IconButton.new(`forget-${id}`, "delete", `Delete the template ${name}`).size("sm").on_click(() => void this.forget(id)));
  }

  // ---- the form ----

  /** One folder: what it is called in the dock, how it gets there and from where. */
  fields(folder, problem, drop) {
    const { id, method } = folder;
    return Card.new()
      .spacing("sm")
      .child(
        Row.new()
          .spacing("sm")
          .child(Input.new(folder.alias).label("Name in the dock").invalid(problem !== "").flex_1().min_w_0())
          .child(IconButton.new(`drop-${id}`, "close", "Leave this folder out").on_click((_, cx) => drop(cx))),
      )
      .child(Input.new(folder.source).label("Folder").prefix(Icon.new("folder").size("sm").ink("muted")))
      .child(
        SegmentedControl.new(`method-${id}`, METHOD_NAMES)
          .index(METHODS.indexOf(method))
          .on_select((index, cx) => {
            folder.method = METHODS[index];
            this.changed(cx);
          }),
      )
      .when(hasBranch(method), (card) => card.child(Input.new(folder.branch).label("Branch").prefix(Icon.new("worktree").size("sm").ink("muted"))))
      .child(Text.new(EXPLAINED[method]).size("sm").ink(isLive(method) ? "warning" : "muted").wrap())
      .when(problem !== "", (card) => card.child(Text.new(problem).size("sm").ink("danger").wrap()));
  }

  /** The projects a folder can come from, those with a session first. */
  offers() {
    const taken = new Set(this.folders.map((one) => text(one.source)));
    const places = placesOf(this.items.value, this.docks.value);
    const rows = projectRows({ places, open: this.sessions.value ?? [], history: [], query: text(this.offer), machine: 0, hidden: false, sort: "recent" });
    return rows.filter(({ project, dock }) => project.cwd && !project.missing && !dock && !taken.has(project.cwd)).slice(0, OFFERED);
  }

  form(problems) {
    const offers = this.offers();
    const full = this.folders.length >= MOST;
    return Section.new("New Dry Dock")
      .spacing("md")
      .child(field("Name", Input.new(this.name).label("Name").size("lg"), "One session starts in it, with all of its folders."))
      .child(field("Description", Input.new(this.description).label("Description").size("lg"), "Kept with a template."))
      .children(this.folders.map((one, i) => this.fields(one, text(one.alias) || text(one.source) ? problems[i] : "", (cx) => this.dropFolder(cx, one))))
      .child(
        Stack.new()
          .spacing("xs")
          .child(
            Row.new()
              .spacing("sm")
              .child(Text.new("Add folders").weight("medium").flex_1())
              .child(Button.new("other-folder").label("Another folder").icon("plus").size("sm").disabled(full).on_click((_, cx) => this.addFolder(cx)))
              .child(
                Button.new("save-template")
                  .label("Save as template")
                  .size("sm")
                  .variant("ghost")
                  .disabled(setupProblems(text(this.name), this.folders.map(this.given)).hint !== "")
                  .on_click(() => void this.saveTemplate(text(this.name), text(this.description), this.folders.map((one) => resource(this.given(one))))),
              ),
          )
          .child(SearchInput.new(this.offer).label("Find a project"))
          .children(
            offers.map(({ project, name, sessions }) =>
              Row.new()
                .spacing("sm")
                .inset("sm", "xs")
                .label(`Add ${name}`)
                .disabled(full)
                .on_click((_, cx) => this.addFolder(cx, { alias: aliasOf(name), source: project.cwd, method: project.repo === false ? "copy" : "clone" }))
                .child(Icon.new("folder").ink("muted"))
                .child(Text.new(name).flex_none())
                .child(note(project.cwd).size("xs").flex_1())
                .when(sessions.length > 0, (row) => row.child(Badge.new("Open")))
                .child(Icon.new("plus").size("sm").ink("muted")),
            ),
          )
          .when(offers.length === 0, (it) => it.child(note(text(this.offer) ? "No project has these words." : "No other project on this machine."))),
      );
  }

  render() {
    if (!this.modal.is_open()) return Stack.new();
    const docks = this.docks.value ?? [];
    const recipes = this.recipes.value ?? [];
    const query = text(this.find);
    const found = (one) => matches(query, one.name, one.description, ...(one.resources ?? []).flatMap((each) => [each.alias, each.method, each.branch, each.source]));
    const [shownDocks, shownRecipes] = [docks.filter(found), recipes.filter(found)];
    const { hint, problems } = setupProblems(text(this.name), this.folders.map(this.given));
    const denied = this.allowed.value?.add_project === false;
    const list = Stack.new()
      .spacing("lg")
      .when(docks.length + recipes.length > 3, (list) => list.child(SearchInput.new(this.find).label("Find a dock")))
      .child(
        Section.new("Docks")
          .count(shownDocks.length)
          .spacing("sm")
          .children(shownDocks.map((dock) => this.dockCard(dock)))
          .when(shownDocks.length === 0, (section) =>
            section.child(
              Stack.new()
                .h(130)
                .flex_none()
                .child(EmptyState.new(query ? "No matching docks" : "No Dry Docks yet").icon("dry-dock").description(query ? "Try another word." : "Name one here and choose its folders.")),
            ),
          ),
      )
      .when(shownRecipes.length > 0, (list) => list.child(Section.new("Templates").count(shownRecipes.length).spacing("sm").children(shownRecipes.map((recipe) => this.recipeRow(recipe)))));
    const modal = FormModal.new(this.modal, "Dry Docks")
      .description("One session, with folders from several places. Not a sandbox: an agent can still reach the rest.")
      .width(WIDTH)
      .submit_label("Create & open")
      .submit_disabled(hint !== "" || denied)
      .submitting(this.sending)
      .footer_action(note(this.asked ? "Answer Deckhand's question to create it." : denied ? "Docks are made at the host itself." : hint))
      .on_submit((cx) => this.create(cx))
      .on_close((_, cx) => this.closed(cx))
      .child(
        Row.new()
          .align("stretch")
          .spacing("lg")
          .h(HEIGHT)
          .child(Stack.new().w(LIST).flex_none().min_h_0().child(ScrollArea.new("docks").child(list)))
          .child(Divider.new().vertical())
          .child(Stack.new().flex_1().min_w_0().min_h_0().child(ScrollArea.new("new-dock").child(this.form(problems)))),
      );
    return Stack.new()
      .child(modal)
      .child(
        ConfirmModal.new(this.question, "Discard changes?", "What you changed here has not been saved.")
          .confirm_label("Discard")
          .cancel_label("Keep editing")
          .danger()
          .on_confirm(() => {
            this.modal.dismiss();
            this.next();
          }),
      );
  }
}
