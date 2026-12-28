// The Dry Docks: one session's workspace made of folders from several places. A dialog over the work
// with the docks there are and the templates, and beside them the one that is chosen or the form of a new one.
// `setUi({ dry_dock_open: true })` opens it, and so does the action `new_dry_dock`; closed, it draws nothing.

import { View } from "gpui-kit";
import { Area, Badge, Button, ConfirmModal, Icon, IconButton, Input, InputState, OverlayState, Row, SearchInput, SegmentedControl, Stack, StatusPill, Text } from "deckhand-ui";
import { setUi, store, toast, watch } from "deckhand";
import { body, buttons, detail, frame, group, header, inside, railNote, railRow, railTitle, row, split, toolbar } from "../modals/chrome.js";
import { browseButton } from "../modals/folder.js";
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
    this.next = (cx) => {};
    this.discarding = "";
    this.cancelling = false;
    this.createGen = 0;
    // while it is closed no change draws it. One with a draft stays open though it is not wanted any more
    const shown = (read) => (s) => (isWanted(s) || this.modal.is_open() ? read(s) : null);
    this.docks = follow(shown((s) => s.workspaces.docks), (docks) => this.arrived(docks ?? []));
    this.recipes = watch(shown((s) => s.workspaces.dock_recipes));
    this.items = watch(shown((s) => s.workspaces.items));
    this.allowed = watch(shown((s) => s.workspaces.allowed));
    this.sessions = watch(shown((s) => s.sessions.open));

    let before = 0;
    const wanted = follow(
      (s) => (s.ui.dry_dock_open === true ? 1 : 0) | (s.navigation.focus_widget === "dry_dock" ? 2 : 0),
      (mask) => {
        if (mask & 1) this.cancelling = false;
        if ((mask & 2) && !this.cancelling && store.getState().ui.dry_dock_pending === true) {
          Promise.resolve().then(() => setUi({ dry_dock_pending: null }));
        }
        if ((mask & ~before) && !(this.cancelling && (mask & 1) === 0)) this.modal.open();
        else if (mask === 0) this.unwanted();
        before = mask;
      },
    );
    before = wanted.value;
    if (wanted.value > 0) this.modal.open();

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
    this.opened = ""; // the dock that is shown; none while it is the form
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

  addingDraft() {
    return this.adding !== null && [this.adding.source, this.adding.alias, this.adding.branch].some((state) => text(state) !== "");
  }

  /** Whether closing it would lose something. */
  drafted() {
    return text(this.name) !== "" || text(this.description) !== "" || this.folders.length > 0 || this.addingDraft();
  }

  askDiscard(next, message = "Your unsaved Dry Dock changes will be lost.") {
    this.discarding = message;
    this.next = next;
    this.question.open();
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
      this.askDiscard(() => {
        this.modal.dismiss();
        next();
      });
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
    this.askDiscard(() => this.modal.dismiss());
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
  startFrom(cx, from, recipe = null) {
    if (!this.drafted()) return this.fill(cx, from, recipe);
    this.askDiscard((cx) => this.fill(cx, from, recipe), "Starting from this copy will replace your unsaved Dry Dock changes.");
    cx.notify();
  }

  fill(cx, { name = "", description = "", resources = [] }, recipe = null) {
    this.reset();
    this.name.set_value(name);
    this.description.set_value(description);
    this.folders = resources.map((one) => this.folder(cx, one));
    Object.assign(this, { recipe, opened: "" });
    this.changed(cx);
  }

  reset() {
    this.createGen++;
    this.release(...this.folders, ...(this.adding ? [this.adding] : []));
    Object.assign(this, { folders: [], recipe: null, sending: false, asked: null, adding: null });
    for (const state of [this.name, this.description, this.offer]) state.set_value("");
  }

  create(cx) {
    const [name, folders] = [text(this.name), this.folders.map(this.given)];
    if (this.sending || setupProblems(name, folders).hint) return;
    const had = new Set((this.docks.value ?? []).map((dock) => dock.id));
    const gen = ++this.createGen;
    this.set(cx, { sending: true, asked: null });
    cx.spawn(async (cx) => {
      const from = (this.recipes.value ?? []).some((one) => one.id === this.recipe) ? { recipe_id: this.recipe } : {};
      const result = await send({ type: "dry_dock_create", name, resources: folders.map(resource), open: true, ...from });
      if (gen !== this.createGen) return;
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
    const state = store.getState();
    const focused = state.navigation.focus_widget === "dry_dock";
    const pending = state.ui.dry_dock_pending === true;
    setUi({ dry_dock_open: false, ...(pending ? { dry_dock_pending: null } : {}) });
    if (focused || pending) {
      if (pending && !focused) this.cancelling = true;
      void send({ type: "set_focus", widget: "" }).finally(() => (this.cancelling = false));
    }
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

  /** Shows a dock, or the form with `""`. What was typed for another dock's next folder goes. */
  choose(cx, id) {
    if (this.opened === id) return;
    if (!this.addingDraft()) return this.showDock(cx, id);
    this.askDiscard((cx) => this.showDock(cx, id), "Switching docks will discard the folder you’re adding.");
    cx.notify();
  }

  showDock(cx, id) {
    if (this.adding) this.release(this.adding);
    Object.assign(this, { adding: null, opened: id });
    this.changed(cx);
  }

  sessionsOf = (dock) => (this.sessions.value ?? []).filter((s) => dock.project > 0 && s.project === dock.project && !s.home);

  dockRow(dock) {
    const { id, name, resources = [] } = dock;
    return railRow(
      {
        icon: "dry-dock",
        name,
        about: resources.map((one) => one.alias).join(" / ") || "No folders",
        label: `${name}, ${count(resources.length, "folder")}`,
        selected: this.opened === id,
        go: (cx) => this.choose(cx, id),
      },
      this.status(dock, this.sessionsOf(dock)),
    );
  }

  dockDetail(cx, dock) {
    const { id, name, resources = [], root } = dock;
    const sessions = this.sessionsOf(dock);
    const [latest] = [...sessions].sort((a, b) => (b.shown_at ?? 0) - (a.shown_at ?? 0));
    const template = resources.map(resource);
    const whole = resources.length > 0 && resources.every((one) => one.source);
    const tool = (key, icon, label, act, off = false) => Button.new(`${key}-${id}`).label(label).icon(icon).size("sm").disabled(off).on_click((_, cx) => act(cx));
    return detail(
      header(cx,
        { id: "docks", icon: "dry-dock", title: name, about: root ?? "", close: (cx) => this.leave(cx, () => {}) },
        resources.some((one) => one.live_write) && Badge.new("Live").tone("warning"),
        Button.new(`open-${id}`).label("Open").icon("arrow-right").variant("primary").on_click((_, cx) => this.open(cx, dock, latest)),
      ),
      toolbar(
        tool("add", "plus", "Add a folder", (cx) => this.set(cx, { adding: this.adding ?? this.folder(cx) }), this.adding !== null || resources.length >= MOST),
        tool("duplicate", "copy", "Duplicate", (cx) => this.startFrom(cx, { name: `${name} copy`, resources }), !whole),
        tool("template", "layout-dashboard", "Save as template", () => void this.saveTemplate(name, "", template), !whole),
        tool("reveal", "folder-open", "Reveal", () => void send({ type: "reveal_in_finder", path: root }), !root),
      ),
      body("dock", [
        this.adding !== null && this.addFields(dock),
        group("Folders", resources.length, resources.length === 0 && inside(note("No folders yet.")), resources.map((one) => this.resourceRow(dock, one, latest))),
        sessions.length > 0 &&
          group(
            "Sessions",
            sessions.length,
            sessions.map((s) => row({ icon: Icon.new("square-terminal").ink("muted"), name: titleOf(s) }, StatusPill.new(...statusOf(s)), Button.new(`stop-${id}-${s.id}`).label("Stop").size("sm").on_click(() => void send({ type: "close_session", session: s.id })))),
          ),
      ]),
    );
  }

  resourceRow(dock, { alias, method, branch, source, mount, live_write, live_write_warning }, latest) {
    const identity = Row.new().flex_1().flex_basis(180).min_w_0().spacing("sm")
      .child(Icon.new(hasBranch(method) ? "worktree" : "folder").ink("muted"))
      .child(Stack.new().flex_1().min_w_0()
        .child(Text.new(`${alias}/`).weight("medium").wrap())
        .when(!!source, (it) => it.child(Text.new(source).size("xs").ink("muted").wrap()))
        .when(!!branch, (it) => it.child(Text.new(branch).size("sm").ink("secondary").mono().wrap())));
    return Stack.new().inset("md", "sm").spacing("xs")
      .child(
        Row.new().spacing("sm").flex_wrap().child(identity).child(buttons(
          Badge.new(methodName(method)).tone(live_write ? "warning" : "accent"),
          // the core merges nothing itself: a folder's changes are committed and taken over from there
          hasBranch(method) &&
            !!mount &&
            !!latest &&
            Button.new(`changes-${dock.id}-${alias}`)
              .label("Changes")
              .size("sm")
              .on_click((_, cx) =>
                this.leave(cx, () => {
                  void send({ type: "changes_open", session: latest.id, path: mount });
                  void send({ type: "focus_session", session: latest.id });
                }),
              ),
          Button.new(`remove-${dock.id}-${alias}`)
            .label(method === "symlink" ? "Unlink" : "Discard")
            .size("sm")
            .on_click(() => void send({ type: "dry_dock_remove_resource", dock_id: dock.id, alias })),
        )),
      )
      .when(!!live_write, (it) => it.child(Text.new(live_write_warning || EXPLAINED[method]).size("sm").ink("warning").wrap()));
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
    const drop = (cx) => {
      this.release(this.adding);
      this.adding = null;
      this.changed(cx);
    };
    return group(
      "Add a folder",
      0,
      this.fields(draft, given.alias || given.source ? problem : "", drop),
      inside(Row.new().justify("end").child(Button.new(`add-folder-${id}`).label("Add folder").size("sm").disabled(problem !== "").on_click(add))),
    );
  }

  // ---- templates ----

  async forget(id) {
    const { ok } = await send({ type: "dry_dock_recipe_delete", id });
    if (ok && this.recipe === id) this.recipe = null;
  }

  recipeRow(recipe) {
    const { id, name, description, resources = [] } = recipe;
    return railRow(
      {
        icon: "layout-dashboard",
        name,
        about: description || resources.map((one) => one.alias).join(" / "),
        label: `Use the template ${name}`,
        selected: this.opened === "" && this.recipe === id,
        go: (cx) => this.startFrom(cx, recipe, id),
      },
      IconButton.new(`forget-${id}`, "delete", `Delete the template ${name}`).size("sm").on_click(inner(() => void this.forget(id))),
    );
  }

  // ---- the form ----

  /** One folder: what it is called in the dock, how it gets there and from where. */
  fields(folder, problem, drop) {
    const { id, method } = folder;
    return inside(
      Row.new()
        .spacing("sm")
        .child(Input.new(folder.alias).label("Name in the dock").invalid(problem !== "").flex_1().min_w_0())
        .child(IconButton.new(`drop-${id}`, "close", "Leave this folder out").on_click((_, cx) => drop(cx))),
      Row.new()
        .spacing("sm")
        .child(Input.new(folder.source).label("Folder").prefix(Icon.new("folder").size("sm").ink("muted")).flex_1().min_w_0())
        .child(
          browseButton(`browse-${id}`, (path) => {
            if (this.adding !== folder && !this.folders.includes(folder)) return; // it was left out meanwhile
            folder.source.set_value(path);
            if (text(folder.alias) === "") folder.alias.set_value(aliasOf(path.split("/").pop()));
          }),
        ),
      SegmentedControl.new(`method-${id}`, METHOD_NAMES)
        .index(METHODS.indexOf(method))
        .on_select((index, cx) => {
          folder.method = METHODS[index];
          this.changed(cx);
        }),
      hasBranch(method) && Input.new(folder.branch).label("Branch").prefix(Icon.new("worktree").size("sm").ink("muted")),
      Text.new(EXPLAINED[method]).size("sm").ink(isLive(method) ? "warning" : "muted").wrap(),
      problem !== "" && Text.new(problem).size("sm").ink("danger").wrap(),
    );
  }

  /** The projects a folder can come from, those with a session first. */
  offers() {
    const taken = new Set(this.folders.map((one) => text(one.source)));
    const places = placesOf(this.items.value, this.docks.value);
    const rows = projectRows({ places, open: this.sessions.value ?? [], history: [], query: text(this.offer), machine: 0, hidden: false, sort: "recent" });
    return rows.filter(({ project, dock }) => project.cwd && !project.missing && !dock && !taken.has(project.cwd)).slice(0, OFFERED);
  }

  form(cx, { hint, problems }, denied) {
    const offers = this.offers();
    const full = this.folders.length >= MOST;
    const missing = this.asked ? "Answer Deckhand's question to create it." : denied ? "Docks are made at the host itself." : hint;
    return detail(
      header(cx,
        {
          id: "docks",
          icon: "dry-dock",
          title: "New Dry Dock",
          about: "Multiple folders, one session",
          close: (cx) => this.leave(cx, () => {}),
        },
        Button.new("save-template")
          .label("Save as template")
          .variant("ghost")
          .disabled(hint !== "")
          .on_click(() => void this.saveTemplate(text(this.name), text(this.description), this.folders.map((one) => resource(this.given(one))))),
        Button.new("create-dock").label("Create & open").variant("primary").disabled(hint !== "" || denied).loading(this.sending).on_click((_, cx) => this.create(cx)),
      ),
      body("new-dock", [
        missing !== "" && note(missing).wrap(),
        group("About", 0, inside(field("Name", Input.new(this.name).label("Name")), field("Description", Input.new(this.description).label("Description"), "Kept with a template."))),
        this.folders.length > 0 && group("Folders", this.folders.length, this.folders.map((one, i) => this.fields(one, text(one.alias) || text(one.source) ? problems[i] : "", (cx) => this.dropFolder(cx, one)))),
        group(
          "Add folders",
          0,
          inside(
            Row.new()
              .spacing("sm")
              .child(SearchInput.new(this.offer).label("Find a project").flex_1())
              .child(Button.new("other-folder").label("Another folder").icon("plus").size("sm").disabled(full).on_click((_, cx) => this.addFolder(cx))),
          ),
          offers.map(({ project, name, sessions }) =>
            row(
              { icon: Icon.new("folder").ink("muted"), name, about: project.cwd, label: `Add ${name}`, disabled: full, go: (cx) => this.addFolder(cx, { alias: aliasOf(name), source: project.cwd, method: project.repo === false ? "copy" : "clone" }) },
              sessions.length > 0 && Badge.new("Open"),
              Icon.new("plus").size("sm").ink("muted"),
            ),
          ),
          offers.length === 0 && inside(note(text(this.offer) ? "No matching projects." : "No other projects on this machine.")),
        ),
        note("Not a sandbox: an agent in a dock can still reach the rest of this Mac.").wrap(),
      ]),
    );
  }

  render(cx) {
    if (!this.modal.is_open()) return Stack.new();
    const docks = this.docks.value ?? [];
    const recipes = this.recipes.value ?? [];
    const query = text(this.find);
    const found = (one) => matches(query, one.name, one.description, ...(one.resources ?? []).flatMap((each) => [each.alias, each.method, each.branch, each.source]));
    const [shownDocks, shownRecipes] = [docks.filter(found), recipes.filter(found)];
    const chosen = docks.find((dock) => dock.id === this.opened); // one that is gone leaves the form
    const problems = setupProblems(text(this.name), this.folders.map(this.given));
    const denied = this.allowed.value?.add_project === false;
    const list = split("docks", this.find);
    const left = [
      railRow({ icon: "plus", name: "New Dry Dock", selected: !chosen && !this.recipe, go: (cx) => this.choose(cx, "") }),
      railTitle("Docks"),
      ...shownDocks.map((dock) => this.dockRow(dock)),
      shownDocks.length === 0 && railNote(query ? "No matching docks." : "No Dry Docks yet."),
      shownRecipes.length > 0 && railTitle("Templates"),
      ...shownRecipes.map((recipe) => this.recipeRow(recipe)),
    ];
    for (const one of left) if (one) list.row(one);
    const modal = frame(this.modal, "Dry Docks", "split")
      .submit_disabled(!!chosen || problems.hint !== "" || denied)
      .submitting(this.sending)
      .on_submit((cx) => this.create(cx)) // Enter in the form
      .on_close((_, cx) => this.closed(cx))
      .child(list.detail(chosen ? this.dockDetail(cx, chosen) : this.form(cx, problems, denied)));
    return Area.new("dock")
      .child(modal)
      .child(
        ConfirmModal.new(this.question, "Discard changes?", this.discarding)
          .confirm_label("Discard")
          .cancel_label("Keep editing")
          .danger()
          .on_confirm((cx) => this.next(cx)),
      );
  }
}
