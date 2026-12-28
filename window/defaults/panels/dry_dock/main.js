// The Dry Docks: one session's workspace made of folders from several places. A dialog over the work
// with the docks there are and the templates, and beside them the one that is chosen or the form of a new one.
// `setUi({ dry_dock_open: true })` opens it, and so does the action `new_dry_dock`; closed, it draws nothing.

import { View } from "gpui-kit";
import { Area, Badge, Button, ConfirmModal, Icon, IconButton, Input, InputState, OverlayState, Row, SearchInput, SegmentedControl, Stack, StatusPill, Text } from "deckhand-ui";
import { command, setUi, store, toast, watch } from "deckhand";
import { shallow } from "../../lib/store.js";
import { plural } from "../../lib/words.js";
import { body, buttons, detail, frame, group, header, inside, railNote, railRow, railTitle, row, split, toolbar } from "../modals/chrome.js";
import { browseButton } from "../modals/folder.js";
import { about, byUse, inRow, isOffline, machineOf, may, note, online, send, shows, statusOf, titleOf } from "../modals/parts.js";
import { went, whyNot } from "../settings/model.js";
import { follow } from "../sidebar/act.js";
import { matches } from "../sidebar/model.js";

/** @typedef {import("../../lib/store.js").DeckhandState} State */
/** @typedef {import("../../lib/protocol.gen.js").DockRow} Dock */
/** @typedef {import("../../lib/protocol.gen.js").DockMethod} Method */
/** @typedef {import("../../lib/protocol.gen.js").DockResource} Resource */
/** @typedef {import("../../lib/protocol.gen.js").DockedResource} Docked */
/** @typedef {import("../../lib/protocol.gen.js").RecipeRow} Recipe */
/** @typedef {import("../../lib/protocol.gen.js").SessionRow} Session */
/** @typedef {import("gpui-kit").Context} Context */
/** What a folder's fields have. @typedef {{ alias: string, method: Method, source: string, branch?: string }} Given */

// ---- what a dock can be made of ----

/** The ways a folder gets into a dock: the core's names, and as they are read. @type {Method[]} */
export const METHODS = ["worktree", "copy", "symlink"];
export const METHOD_NAMES = ["Worktree", "Copy", "Symlink"];

/** What each way means for the folder it comes from. @type {Record<Method, string>} */
export const EXPLAINED = {
  worktree: "A separate checkout. Its branches, commits and stashes are in the original repository.",
  clone: "A separate clone of the repository, independent from the original.",
  copy: "A snapshot of the folder, without Git history or sign-in files.",
  symlink: "The original folder itself, not a copy: every edit reaches it.",
};

const hasBranch = (/** @type {Method} */ method) => method === "worktree";
/** Whether work in the dock reaches the original. */
const isLive = (/** @type {Method} */ method) => method !== "copy" && method !== "clone";

/** How many folders a dock can have. */
export const MOST = 32;

const badBranch = (branch) => branch.length > 200 || /^[-/]|[/.]$|\.lock$|\.\.|@\{|[\s~^:?*[\\]/.test(branch);

/** What is wrong with a folder of a dock that has `taken` aliases already; `""`: nothing. @param {Given} folder @param {string[]} taken */
export function folderProblem({ alias, method, source, branch = "" }, taken) {
  if (alias.length > 64) return "Shorten the name to 64 characters.";
  if (!/^[\w.-]+$/.test(alias)) return "Name it with letters, digits, . - _ and no spaces.";
  if (/^[.-]|\.\./.test(alias)) return "A name does not start with . or - or have .. in it.";
  if (taken.some((other) => other.toLowerCase() === alias.toLowerCase())) return `There is a folder ${alias} already.`;
  if (!/^~?\//.test(source)) return "Give the folder's full path, from / or ~/ on.";
  if (hasBranch(method) && badBranch(branch)) return "Give a Git branch name without spaces, as feature/checkout.";
  return "";
}

/**
 * What is wrong with a whole setup: with its folders, in their order, and the first thing to put right.
 * @param {string} name @param {Given[]} folders @returns {{ hint: string, problems: string[] }}
 */
export function setupProblems(name, folders) {
  const problems = folders.map((folder, i) => folderProblem(folder, folders.slice(0, i).map((other) => other.alias)));
  const named = name === "" || /[<>/\\]/.test(name) ? "Name the dock, without slashes or angle brackets." : name.length > 120 ? "Shorten the dock's name to 120 characters." : "";
  return { hint: named || (folders.length === 0 ? "Add at least one folder." : problems.find(Boolean) || ""), problems };
}

/** A folder as the core's commands take it. @param {Given} folder @returns {Resource} */
export const resource = ({ alias, method, source, branch }) => ({ alias, method, source, ...(hasBranch(method) && branch ? { branch } : {}) });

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
const isWanted = (/** @type {State} */ s) => s.ui.dry_dock_open === true || s.views.navigation?.focus === "dry_dock";

const read = shows("workspaces", "projects", "sessions", "actions");
/** @typedef {ReturnType<typeof read>} Read */

/** The sessions to look at first have the first of these. */
const FIRST = ["waiting", "error", "question", "unseen", "working"];
const rankOf = (/** @type {Session} */ { mark, unseen }) => (FIRST.indexOf(mark === "quiet" && unseen ? "unseen" : mark) + FIRST.length + 1) % (FIRST.length + 1);

const text = (state) => state.value().trim();

export default class DryDocks extends View {
  init(_, cx) {
    this.cx = cx; // good across an `await`, which a handler's is not
    this.modal = OverlayState.new("modal");
    this.question = OverlayState.new("modal"); // whether to leave a draft for `next`
    this.next = (cx) => {};
    this.discarding = "";
    this.cancelling = false;
    this.turn = 0; // of the new dock's form: an answer to what an earlier one sent is not for this one
    // while it is closed no change draws it. One with a draft stays open though it is not wanted any more
    this.state = watch((s) => (isWanted(s) || this.modal.is_open() ? read(s) : null), shallow);
    this.visit = 0; // goes up when it closes
    this.problem = ""; // why the docks can't be read
    this.stale = follow((s) => isWanted(s) && !isOffline(s), (now) => void (this.stale = now)).value;

    let before = 0;
    const wanted = follow(
      (s) => (s.ui.dry_dock_open === true ? 1 : 0) | (s.views.navigation?.focus === "dry_dock" ? 2 : 0),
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
    /** What was sent for the docks there are, and is not answered. @type {Set<string>} */
    this.busy = new Set();
    this.opened = ""; // the dock that is shown; none while it is the form
    this.adding = null; // the folder that is added to that one
  }

  /** Changes fields of this view and draws it again. */
  set(cx, fields) {
    Object.assign(this, fields);
    cx.notify();
  }

  /** Why there are none to see. A draw may not ask, so a timer does, which is this view's own. */
  arrive() {
    if (!this.stale) return;
    this.stale = false;
    this.cx.timer.after(0, () => void this.look());
  }

  async look() {
    if (!this.state.value || this.state.value.workspaces || this.state.value.offline) return;
    const { visit } = this;
    const ended = await command({ type: "dock.list" });
    if (visit !== this.visit) return;
    this.problem = whyNot(ended);
    this.cx.notify();
  }

  /** Sends one, and holds its button until that is over. @param {string} key @param {import("../../lib/store.js").PanelCommand} request @param {() => void} [done] */
  act(cx, key, request, done) {
    if (this.busy.has(key)) return;
    this.busy.add(key);
    cx.spawn(async (cx) => {
      if (went(await send(request))) done?.();
      this.busy.delete(key);
      cx.notify();
    });
    cx.notify();
  }

  // ---- the new dock ----

  /** A folder's fields. @param {Partial<Given>} [given] */
  folder({ alias = "", method = "copy", source = "", branch = "" } = {}) {
    const one = { id: ++this.made, method, sending: false, alias: InputState.new("Name in the dock", alias), source: InputState.new("/path/to/folder", source), branch: InputState.new("Branch (optional)", branch) };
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

  /** @returns {Given} */
  given = (folder) => ({ method: folder.method, alias: text(folder.alias), source: text(folder.source), branch: text(folder.branch) });

  addFolder(cx, given) {
    if (this.folders.length < MOST) this.folders.push(this.folder(given));
    this.changed(cx);
  }

  dropFolder(cx, folder) {
    this.folders = this.folders.filter((one) => one !== folder);
    this.release(folder);
    this.changed(cx);
  }

  /** Starts the form from a template, or from a dock there is. @param {Context} cx @param {{ name: string, description?: string, resources: Resource[] }} from @param {string | null} recipe */
  startFrom(cx, from, recipe = null) {
    if (!this.drafted()) return this.fill(cx, from, recipe);
    this.askDiscard((cx) => this.fill(cx, from, recipe), "Starting from this copy will replace your unsaved Dry Dock changes.");
    cx.notify();
  }

  fill(cx, { name, description = "", resources }, recipe = null) {
    this.reset();
    this.name.set_value(name);
    this.description.set_value(description);
    this.folders = resources.map((one) => this.folder(one));
    Object.assign(this, { recipe, opened: "" });
    this.changed(cx);
  }

  reset() {
    this.turn++;
    this.release(...this.folders, ...(this.adding ? [this.adding] : []));
    Object.assign(this, { folders: [], recipe: null, sending: false, adding: null });
    for (const state of [this.name, this.description, this.offer]) state.set_value("");
  }

  /** All that is typed for the new dock. */
  draft() {
    return { name: text(this.name), description: text(this.description), folders: this.folders.map(this.given) };
  }

  create(cx) {
    const draft = this.draft();
    const { name, folders } = draft;
    const v = this.state.value;
    if (this.sending || setupProblems(name, folders).hint || !may(v, "dock.create")) return;
    const turn = ++this.turn;
    const recipe = v.workspaces?.recipes.find((one) => one.recipe === this.recipe)?.recipe;
    this.set(cx, { sending: true });
    cx.spawn(async (cx) => {
      // (what reaches originals Deckhand asks about first: the draft stays until the dock is there)
      const ended = await send({ type: "dock.create", name, resources: folders.map(resource), open: true, ...(recipe && { recipe }) });
      if (ended.end === "ok") this.ready(name, ended.reply);
      if (turn !== this.turn) return;
      this.set(cx, { sending: false });
      if (!went(ended) || JSON.stringify(this.draft()) !== JSON.stringify(draft)) return; // it was refused, or typed on
      const { adding } = this;
      this.adding = null;
      this.reset();
      this.set(cx, { adding });
      if (this.drafted()) return this.changed(cx); // of a folder for another dock
      void send({ type: "view.left_tab", tab: "sessions", keep_layout: true });
      this.question.dismiss();
      this.modal.dismiss();
    });
  }

  /** @param {string} name @param {import("../../lib/protocol.gen.js").DockReply} made */
  ready(name, { project, missing = [], tools_problem: problem }) {
    const but = [!project && "It could not be opened as a project.", missing.length > 0 && `These tools of its template are not here: ${missing.join(", ")}.`, problem].filter(Boolean);
    toast(`${name} is ready`, "success");
    if (but.length > 0) toast(but.join(" "), "warning");
  }

  closed(cx) {
    this.visit++;
    this.reset();
    this.find.set_value("");
    this.set(cx, { opened: "", problem: "" });
    const { views, ui } = store.getState();
    const focused = views.navigation?.focus === "dry_dock";
    const pending = ui.dry_dock_pending === true;
    setUi({ dry_dock_open: false, ...(pending ? { dry_dock_pending: null } : {}) });
    if (focused || pending) {
      if (pending && !focused) this.cancelling = true;
      void send({ type: "view.focus", widget: "" }).finally(() => (this.cancelling = false));
    }
  }

  /** @param {string} name @param {string} description @param {Resource[]} resources */
  saveTemplate(cx, name, description, resources) {
    this.act(cx, "template", { type: "dock.recipe_save", name, resources, ...(description && { description }) }, () => toast(`Saved the template ${name}`, "success"));
  }

  // ---- the docks there are ----

  /** A dock is a project like any other: opening it selects that, and shows its session if it has one. @param {Context} cx @param {Dock} dock @param {Session} [session] */
  open(cx, { dock, project }, session) {
    this.leave(cx, async () => {
      if (!went(await send(project ? { type: "project.select", project } : { type: "project.add", what: { kind: "dock", dock } }))) return;
      if (session) await send({ type: "session.focus", session: session.session });
      else setUi({ new_menu_open: true });
    });
  }

  /** What a dock is up to, by its sessions. @param {Dock} dock @param {Session[]} sessions */
  status({ dock, project }, sessions) {
    if (!online(this.state.value, dock)) return StatusPill.new("neutral", "Offline");
    if (!project) return StatusPill.new("neutral", "Not open");
    if (!this.state.value.sessions) return StatusPill.new("neutral", "Not read yet");
    if (sessions.length === 0) return StatusPill.new("neutral", "No session");
    return StatusPill.new(...statusOf(sessions.toSorted((a, b) => rankOf(a) - rankOf(b))[0]));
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

  /** Its sessions, the one that was used last first. @param {Dock} dock */
  sessionsOf = ({ project }) => byUse(Object.values(this.state.value.sessions ?? {}).filter((s) => project && s.project === project));

  dockRow(/** @type {Dock} */ dock) {
    const { dock: id, name, resources } = dock;
    return railRow(
      {
        icon: "dry-dock",
        name,
        about: resources.map((one) => one.resource.alias).join(" / ") || "No folders",
        label: `${name}, ${plural(resources.length, "folder")}`,
        selected: this.opened === id,
        go: (cx) => this.choose(cx, id),
      },
      this.status(dock, this.sessionsOf(dock)),
    );
  }

  dockDetail(cx, /** @type {Dock} */ dock) {
    const v = this.state.value;
    const { dock: id, name, resources, folder } = dock;
    const sessions = this.sessionsOf(dock);
    const [latest] = sessions;
    const template = resources.map((one) => one.resource);
    const local = !machineOf(id); // (a path of another machine means nothing here)
    const up = online(v, id);
    const whole = resources.length > 0 && local;
    const tool = (key, icon, label, act, off = false) => Button.new(`${key}-${id}`).label(label).icon(icon).size("sm").disabled(off).on_click((_, cx) => act(cx));
    return detail(
      header(cx,
        { id: "docks", icon: "dry-dock", title: name, about: about(v.offline, folder ?? ""), close: (cx) => this.leave(cx, () => {}) },
        resources.some((one) => one.live) && Badge.new("Live").tone("warning"),
        Button.new(`open-${id}`).label("Open").icon("arrow-right").variant("primary").disabled(!up || !may(v, dock.project ? "project.select" : "project.add")).on_click((_, cx) => this.open(cx, dock, latest)),
      ),
      toolbar(
        tool("add", "plus", "Add a folder", (cx) => this.set(cx, { adding: this.adding ?? this.folder() }), !local || this.adding !== null || resources.length >= MOST || !may(v, "dock.add_resource")),
        tool("duplicate", "copy", "Duplicate", (cx) => this.startFrom(cx, { name: `${name} copy`, resources: template }), !whole),
        tool("template", "layout-dashboard", "Save as template", (cx) => this.saveTemplate(cx, name, "", template), !whole || !may(v, "dock.recipe_save") || this.busy.has("template")),
        tool("reveal", "folder-open", "Reveal", () => void send({ type: "file.reveal_outside", path: folder }), !local || !folder || !may(v, "file.reveal_outside")),
      ),
      body("dock", [
        this.adding !== null && this.addFields(dock),
        group("Folders", resources.length, resources.length === 0 && inside(note("No folders yet.")), resources.map((one) => this.resourceRow(dock, one, latest))),
        sessions.length > 0 && group("Sessions", sessions.length, sessions.map((s) => this.sessionRow(id, s))),
      ]),
    );
  }

  /** @param {string} dock @param {Session} s */
  sessionRow(dock, s) {
    const key = `stop-${dock}-${s.session}`;
    return row(
      { icon: Icon.new("square-terminal").ink("muted"), name: titleOf(s) },
      StatusPill.new(...statusOf(s)),
      Button.new(key).label("Stop").size("sm").disabled(!online(this.state.value, dock) || !may(this.state.value, "session.close") || this.busy.has(key)).on_click((_, cx) => this.act(cx, key, { type: "session.close", session: s.session })),
    );
  }

  /** @param {Dock} dock @param {Docked} docked @param {Session} [latest] */
  resourceRow({ dock }, { resource: { alias, method, branch, source }, at, live, warning }, latest) {
    const v = this.state.value;
    const local = !machineOf(dock);
    const key = `remove-${dock}-${alias}`;
    const identity = Row.new().flex_1().flex_basis(180).min_w_0().spacing("sm")
      .child(Icon.new(hasBranch(method) ? "worktree" : "folder").ink("muted"))
      .child(Stack.new().flex_1().min_w_0()
        .child(Text.new(`${alias}/`).weight("medium").wrap())
        .when(!!source, (it) => it.child(Text.new(source).size("xs").ink("muted").wrap()))
        .when(!!branch, (it) => it.child(Text.new(branch).size("sm").ink("secondary").mono().wrap())));
    return Stack.new().inset("md", "sm").spacing("xs")
      .child(
        Row.new().spacing("sm").flex_wrap().child(identity).child(buttons(
          Badge.new(METHOD_NAMES[METHODS.indexOf(method)]).tone(live ? "warning" : "accent"),
          // the core merges nothing itself: a folder's changes are committed and taken over from there
          hasBranch(method) &&
            !!at &&
            !!latest &&
            Button.new(`changes-${dock}-${alias}`)
              .label("Changes")
              .size("sm")
              .disabled(!local || !may(v, "changes.open"))
              .on_click((_, cx) =>
                this.leave(cx, () => {
                  void send({ type: "changes.open", session: latest.session, path: at });
                  void send({ type: "session.focus", session: latest.session });
                }),
              ),
          Button.new(key)
            .label(method === "symlink" ? "Unlink" : "Discard")
            .size("sm")
            .disabled(!local || !may(v, "dock.remove_resource") || this.busy.has(key))
            .on_click((_, cx) => this.act(cx, key, { type: "dock.remove_resource", dock, alias })),
        )),
      )
      .when(live, (it) => it.child(Text.new(warning || EXPLAINED[method]).size("sm").ink("warning").wrap()));
  }

  /** One more folder for a dock there is. @param {Dock} dock */
  addFields({ dock, resources }) {
    const draft = this.adding;
    const given = this.given(draft);
    const problem = folderProblem(given, resources.map((one) => one.resource.alias));
    const add = (_, cx) => {
      draft.sending = true;
      cx.spawn(async (cx) => {
        const ended = await send({ type: "dock.add_resource", dock, resource: resource(given) });
        draft.sending = false;
        // its draft goes, unless another is in its place or it is of another folder by now
        if (went(ended) && this.adding === draft && JSON.stringify(this.given(draft)) === JSON.stringify(given)) drop(cx);
        cx.notify();
      });
      cx.notify();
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
      inside(Row.new().justify("end").child(Button.new(`add-folder-${dock}`).label("Add folder").size("sm").loading(draft.sending).disabled(problem !== "" || draft.sending || !may(this.state.value, "dock.add_resource")).on_click(add))),
    );
  }

  // ---- templates ----

  recipeRow(/** @type {Recipe} */ recipe) {
    const { recipe: id, name, description, resources } = recipe;
    const local = !machineOf(id);
    const forget = (cx) => this.act(cx, id, { type: "dock.recipe_delete", recipe: id }, () => void (this.recipe === id && (this.recipe = null)));
    return railRow(
      {
        icon: "layout-dashboard",
        name,
        about: description || resources.map((one) => one.alias).join(" / "),
        label: `Use the template ${name}`,
        selected: this.opened === "" && this.recipe === id,
        go: (cx) => local && this.startFrom(cx, recipe, id),
      },
      IconButton.new(`forget-${id}`, "delete", `Delete the template ${name}`).size("sm").disabled(!local || !may(this.state.value, "dock.recipe_delete") || this.busy.has(id)).on_click(inRow(forget)),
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

  /** The projects a folder can come from, those with a session first, and how many each has. */
  offers() {
    const v = this.state.value;
    const taken = this.folders.map((one) => text(one.source));
    const open = Object.values(v.sessions ?? {});
    return Object.values(v.projects ?? {})
      .map((project) => ({ project, sessions: open.filter((s) => s.project === project.project).length }))
      .filter(({ project: { project, name, folder, missing, hidden, temporary, dock }, sessions }) => !machineOf(project) && !missing && !hidden && !dock && (!temporary || sessions > 0) && !taken.includes(folder) && matches(text(this.offer), name, folder))
      .toSorted((a, b) => Number(b.sessions > 0) - Number(a.sessions > 0) || (b.project.used ?? 0) - (a.project.used ?? 0) || a.project.name.localeCompare(b.project.name))
      .slice(0, OFFERED);
  }

  /** @param {Context} cx @param {ReturnType<typeof setupProblems>} problems */
  form(cx, { hint, problems }) {
    const v = this.state.value;
    const offers = this.offers();
    const full = this.folders.length >= MOST;
    const denied = !may(v, "dock.create");
    const missing = v.offline ? "Not connected: your draft stays here." : denied ? "Docks are made at the host itself." : hint;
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
          .disabled(hint !== "" || !may(v, "dock.recipe_save") || this.busy.has("template"))
          .on_click((_, cx) => this.saveTemplate(cx, text(this.name), text(this.description), this.folders.map((one) => resource(this.given(one))))),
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
          offers.map(({ project: { name, folder, repository }, sessions }) =>
            row(
              { icon: Icon.new("folder").ink("muted"), name, about: folder, label: `Add ${name}`, disabled: full, go: (cx) => this.addFolder(cx, { alias: aliasOf(name), source: folder, method: repository ? "worktree" : "copy" }) },
              sessions > 0 && Badge.new("Open"),
              Icon.new("plus").size("sm").ink("muted"),
            ),
          ),
          offers.length === 0 && inside(note(!v.projects ? "The projects are not read yet." : text(this.offer) ? "No matching projects." : "No other projects on this machine.")),
        ),
        note("Not a sandbox: an agent in a dock can still reach the rest of this Mac.").wrap(),
      ]),
    );
  }

  render(cx) {
    if (!this.modal.is_open()) return Stack.new();
    this.arrive();
    const v = this.state.value;
    const { docks = [], recipes = [] } = v.workspaces ?? {};
    const query = text(this.find);
    const found = (/** @type {string} */ name, /** @type {Resource[]} */ all, about = "") => matches(query, name, about, ...all.flatMap((one) => [one.alias, one.method, one.branch, one.source]));
    const shownDocks = docks.filter((one) => found(one.name, one.resources.map((each) => each.resource)));
    const shownRecipes = recipes.filter((one) => found(one.name, one.resources, one.description));
    const chosen = docks.find((one) => one.dock === this.opened); // one that is gone leaves the form
    const problems = setupProblems(text(this.name), this.folders.map(this.given));
    const none = v.workspaces ? (query ? "No matching docks." : "No Dry Docks yet.") : this.problem ? `The docks couldn't be read: ${this.problem}` : "Not read yet.";
    const list = split("docks", this.find);
    const left = [
      railRow({ icon: "plus", name: "New Dry Dock", selected: !chosen && !this.recipe, go: (cx) => this.choose(cx, "") }),
      railTitle("Docks"),
      ...shownDocks.map((dock) => this.dockRow(dock)),
      shownDocks.length === 0 && railNote(none),
      !v.workspaces && this.problem !== "" && Button.new("docks-retry").label("Try again").size("sm").disabled(v.offline).on_click(() => void this.look()),
      shownRecipes.length > 0 && railTitle("Templates"),
      ...shownRecipes.map((recipe) => this.recipeRow(recipe)),
    ];
    for (const one of left) if (one) list.row(one);
    const modal = frame(this.modal, "Dry Docks", "split")
      .submit_disabled(!!chosen || problems.hint !== "" || !may(v, "dock.create"))
      .submitting(this.sending)
      .on_submit((cx) => this.create(cx)) // Enter in the form
      .on_close((_, cx) => this.closed(cx))
      .child(list.detail(chosen ? this.dockDetail(cx, chosen) : this.form(cx, problems)));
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
