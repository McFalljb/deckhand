// What opens over the window: the command palette, ⌘P (find.js), the new session form and the first run's
// welcome. The `ui` slice says which is open; closed, each draws nothing and takes no click.

import { View } from "gpui-kit";
import {
  BrandMark, Button, CommandPalette, ConfirmModal, Divider, FormModal, Icon, Input, InputState, OverlayState, PaletteState, Row, Section, Select, SelectState, Stack, StatusPill, Text, TextArea, TextAreaState,
} from "deckhand-ui";
import { command, run, setUi, toast, watch } from "deckhand";
import { shallow, store } from "../../lib/store.js";
import { browseButton, chooseFolder } from "../modals/folder.js";
import { Prompt } from "../sidebar/dialogs.js";
import { windowTitle } from "../sidebar/title.js";
import { approvalsOf } from "../modals/agents.js";
import { newChat, newSession } from "../sidebar/menus.js";
import { Find } from "./find.js";
import { machineRows } from "./machines.js";
import { BROWSE, HARNESSES, OPENS, canName, canTell, defaultHarness, folderItems, installed, isTab, jump, launch, nameOf, opensFor, paletteItems, projectsOf } from "./model.js";
import { switcher, switcherOf } from "./recent.js";
import { agents, mainFolder, running } from "./setup.js";

/** A session's name, as the core takes it. */
const TITLE_MAX = 80;

/**
 * Sends a command and says why when the core refuses it. What the core wants confirmed it asks itself.
 * The types are of the last released commands: `new_claude_session` has had its `harness` since.
 * A handler that calls this answers nothing (`void`): the window refuses a promise from one.
 * @param {{ type: string; [argument: string]: unknown }} request
 */
async function send(request) {
  const result = await command(/** @type {any} */ (request));
  if (!result.ok && !result.needs_confirmation) toast(result.error || "The core refused it", "danger");
  return result;
}

/** The items of a list are made anew every time: the same words are the same list. */
const same = (a, b) => a === b || JSON.stringify(a) === JSON.stringify(b);

/** Whether `ui` wants a layer open. The window sets `welcome_open` when the core opens "Set up Deckhand…", as it does on the first run. */
const wants = (state, name) => state.ui[name === "welcome" ? "welcome_open" : name] === true;

/** Whether the window opened it at once, and the core was asked and has not answered yet. */
const isPending = (name) => store.getState().ui[`${name}_pending`] === true;

/** The settings while nothing that shows them is open: always this one, so no change of them draws. */
const NO_SETTINGS = Object.freeze({ harnesses: undefined, last_harness: undefined, home: undefined });

/** How long the core is given, each time it is asked anew, to have looked for the agents. */
const PLAN_WAITS = [0, 150, 500, 1000, 2000];

const NO_PLAN = Object.freeze([]);
const NO_RUN = Object.freeze({ term_id: 0, item: "", status: "" });

/** The main folder, as the core's registry of settings has it. */
const homeOf = (settings) => settings.items?.find((one) => one.id === "main_folder")?.value || "";

/** @param {string} text @param {"muted" | "warning"} ink */
const hint = (text, ink = "muted") => Text.new(text).size("sm").ink(ink).wrap();
const field = (label, control, help) => Stack.new().spacing("xs").child(Text.new(label).weight("medium")).child(control).when(help !== undefined, (stack) => stack.child(help));

export default class Overlays extends View {
  init(_, cx) {
    this.cx = cx; // good across an `await`, which a handler's is not

    this.find = new Find(send);
    this.asking = new Prompt(); // what a machine's row asks for
    this.sure = OverlayState.new("modal");
    this.question = null; // what `sure` asks: the title, the words, the yes, and its command
    // each by the field of `ui` that opens it
    this.layers = {
      palette_open: PaletteState.new(),
      quick_open: this.find.state,
      folder_open: PaletteState.new("Open a project or a folder"),
      new_menu_open: OverlayState.new("modal"),
      welcome: OverlayState.new("modal"),
    };
    this.shown = {}; // those this has opened and not seen closed
    this.seen = { left: undefined, explorer: false, ide: false }; // at the last sync()
    this.asked = false; // for the core's Files tab, which is not on yet
    // This is always on screen: what only a layer needs is watched while that layer is open, and is one
    // and the same value while it is not. Else every step of every agent would draw this again.
    this.wanted = watch((s) => [...Object.keys(this.layers).filter((name) => wants(s, name)), s.ui.quick_open_text, JSON.stringify(s.ui.welcome_folder)].join());
    this.items = {
      palette_open: watch((s) => (s.ui.palette_open ? [...paletteItems(s), ...machineRows(s).map(({ does, ...row }) => row)] : null), same),
      folder_open: watch((s) => (s.ui.folder_open ? folderItems(s) : null), same),
    };
    this.offered = {};
    this.switcher = watch(switcherOf, same);

    // what the core has moved: a shortcut, a menu item, the sidebar
    // (`asks`: it moved there since the last sync(), which may come after more than one move; `leaving`: closed
    // before the core said that it is there, which it may still say)
    this.asks = this.leaving = "";
    let had = "";
    this.focus = watch((s) => {
      const now = opensFor(s.navigation.focus_widget, s.navigation.focus_target) || (s.navigation.focus_widget === "project_search" ? "project_search" : "");
      if (now !== had) this.asks = had = now;
      return now;
    });
    this.windowTitle = watch((s) => s.ui.traffic_lights && !s.ui.kit_gallery ? {
      open: s.desk.left_open === true,
      unread: s.notifications?.unread ?? 0, approvals: approvalsOf(s),
    } : null, shallow);
    this.leftTab = watch((s) => s.desk.left_tab);
    this.explorer = watch((s) => s.ui.ide_open === true && (s.ui.ide_tab ?? "explorer") === "explorer");
    this.ideOpen = watch((s) => s.ui.ide_open === true);

    // a new session
    this.on = 0; // the project the form was opened on: it stays among the choices
    this.projects = watch((s) => (s.ui.new_menu_open ? projectsOf(s.workspaces, this.on || s.workspaces.selected).map((one) => ({ value: String(one.id), label: one.cwd ? `${one.display ?? one.label} · ${one.cwd}` : one.display ?? one.label })) : null), same);
    this.settings = watch((s) => (wants(s, "new_menu_open") || wants(s, "welcome") ? { harnesses: s.settings.harnesses, last_harness: s.settings.last_harness, home: homeOf(s.settings) } : NO_SETTINGS), shallow);
    this.sessions = watch((s) => (wants(s, "new_menu_open") ? s.sessions.open : null)); // request() looks for one to open a tab in
    /** The install that Setup shows. */
    this.run = watch((s) => /** @type {any} */ (s.ui.harness_run) ?? NO_RUN, shallow);
    /** What the core would run to install or update each agent; read again when what is known of them changes. In `ui`,
     * for it comes after a draw: what runs then can be nobody's, and `notify` draws nothing. */
    this.plan = watch((s) => /** @type {any} */ (s.ui.setup_plan) ?? NO_PLAN);
    this.recent = watch((s) => (wants(s, "welcome") ? s.workspaces.recent_folders : null));
    this.project = SelectState.new([]);
    this.harness = ""; // "": the default
    this.folder = InputState.new("~/code/project");
    this.addingPath = false;
    this.adding = null;
    this.title = InputState.new("Named by the agent");
    this.prompt = TextAreaState.new("What should the agent do?");
    this.address = InputState.new("localhost:3000");
    for (const state of [this.folder, this.title, this.prompt, this.address]) state.on("change", (_, cx) => this.edited(cx));
    this.elsewhere = ""; // why the form is not on the project that is selected
    this.sending = false;
    /** The sessions that started and are still to be told their name, and pi its prompt: `{ session, harness, title, prompt }`. */
    this.starting = [];
    this.unfollow = undefined; // ends the wait for them

    this.welcomeFolder = InputState.new("~/code/project");
    this.welcomeFolder.on("change", (_, cx) => cx.notify());
    this.mainFolder = InputState.new("~/Deckhand");
    this.mainFolder.on("change", (_, cx) => cx.notify());
    this.offeredFolder = { path: "", why: "" }; // what the core found to be the main folder
  }

  // ---- opening and closing ----

  /** Brings the layers, and the core's side of them, to what `ui` and the core say. After each draw: a draw changes nothing. */
  sync() {
    const was = this.seen;
    this.seen = { left: this.leftTab.value, explorer: this.explorer.value, ide: this.ideOpen.value };
    const { left, explorer, ide } = this.seen;

    const asks = this.asks;
    this.asks = "";
    if (asks === "project_search") {
      this.show("search_project");
      this.release(asks);
    } else if (asks && asks !== this.leaving) setUi({ [asks]: true, ...(isPending(asks) && { [`${asks}_pending`]: null }) });

    // The Explorer drawer lists files on its own so opening it never pulls Work off the session's
    // panes. When a shortcut or menu turns the core's Files tab on, show the Explorer; closing the
    // drawer while Files is active returns to sessions.
    if (!ide && left === "files" && was.ide) send({ type: "set_left_tab", tab: "sessions", keep_layout: true });
    else if (!ide && left === "files" && was.left !== "files") setUi(OPENS.show_files); // (the keyboard is the file's that was opened)

    for (const [name, state] of Object.entries(this.layers)) {
      if (this.shown[name] && !state.is_open()) this.closed(name); // by Escape, or a click beside it
      const wanted = wants(store.getState(), name);
      if (wanted) this.offer(name, state);
      if (wanted && !this.shown[name]) {
        this.shown[name] = true;
        state.open();
        if (name === "new_menu_open") this.focusField();
      } else if (!wanted && this.shown[name]) {
        // a palette closes by the user alone, and a draft asks them first: until then it is still open
        const asks = !("close" in state) || (name === "new_menu_open" && this.isDraft());
        if (asks) setUi({ [name]: true });
        if ("close" in state) asks ? state.close() : state.dismiss();
      }
      // the main folder the core offers: what is typed there by now stays
      const folder = /** @type {{ path: string, why: string } | undefined} */ (store.getState().ui.welcome_folder);
      if (name === "welcome" && wanted && folder) {
        this.offeredFolder = folder;
        if (!this.mainFolder.value()) this.mainFolder.set_value(folder.path);
        setUi({ welcome_folder: null });
      }
      // what is typed in it already: `@` for a symbol
      if (name === "quick_open" && wanted) {
        const text = store.getState().ui.quick_open_text;
        if (text || !this.find.opened) this.find.open(String(text ?? ""));
        if (text) setUi({ quick_open_text: null });
      }
    }
    if (this.adding?.id) this.selectAdded();
    void this.readPlan();
  }

  /** Opens a part of the window. The project's files and its search take the keyboard every time they are asked for, open or not: `ide_search_focus` counts. */
  show(id) {
    const again = id === "search_project" ? { ide_search_focus: Number(store.getState().ui.ide_search_focus ?? 0) + 1 } : id === "show_files" ? { explorer_ask: { what: "focus" } } : {};
    setUi({ ...OPENS[id], ...again });
    if (id === "answer_action_item" && !store.getState().desk.right_open) void send({ type: "set_layout", right_open: true }); // the Inspector has it
  }

  /** What a layer has to choose from, when that is not what it has. */
  offer(name, state) {
    const items = name === "new_menu_open" ? this.projects.value : this.items[name]?.value;
    if (!items || same(items, this.offered[name])) return;
    const opening = !this.offered[name];
    this.offered[name] = items;
    if (name !== "new_menu_open") return state.set_items(items);
    // the form opens on the project the sidebar is on; what is picked in it stays while it is open
    const { workspaces, navigation } = store.getState();
    const [on, chats] = [workspaces.items?.find((one) => one.id === workspaces.selected), workspaces.items?.find((one) => one.group === "chats" && !one.machine)];
    const chat = navigation.focus_target === "new_chat";
    if (opening) this.elsewhere = !chat && on?.machine ? `“${nameOf(on)}” is on another machine, and this starts on this Mac. The + beside it in the Bridge starts a session there.` : "";
    if (opening) this.on = workspaces.selected;
    const chosen = opening ? String(chat && chats ? chats.id : workspaces.selected) : this.project.value();
    this.project.set_options(items);
    const value = items.some((one) => one.value === chosen) ? chosen : items[0]?.value;
    if (value) this.project.set_value(value);
  }

  /** A layer is gone: so is its field, and the core's focus on it. Resolves when the core knows. */
  closed(name) {
    this.shown[name] = false;
    delete this.offered[name];
    if (name === "quick_open") this.find.close();
    if (name === "new_menu_open") this.on = 0;
    const pending = isPending(name);
    setUi({ [name === "welcome" ? "welcome_open" : name]: null, ...(pending && { [`${name}_pending`]: null }) });
    if (name === "welcome") return this.setupClosed();
    return this.release(name, pending);
  }

  /** Gives the core's focus back, unless something else has it by now. `pending`: the core was asked for it, and has not said so yet. */
  async release(name, pending = false) {
    if (pending) this.leaving = name;
    if (pending || this.focus.value === name) await send({ type: "set_focus", widget: "" });
    if (pending) this.leaving = "";
  }

  /** Runs what was chosen, once the palette's focus is given back: an action may take it again. */
  async choose(name, id, aside = false) {
    const front = store.getState().status.active_tab;
    const go = name === "quick_open" && this.find.chosen(id, aside);
    // (the window's BY_HAND: the press's own to ask for, before anything is waited for)
    const at_once = ["undo_replace", "take_back", "restart_session_holder"].includes(id);
    if (at_once) run(id);
    await this.closed(name);
    if (go) return void (await go());
    if (id === "new_chat") return newChat();
    if (id === "new_session") return newSession();
    if (id === "jobs_stop_all" || id === "claude_held_drop") return this.askFirst(id, front);
    const machine = machineRows(store.getState()).find((one) => one.id === id)?.does;
    if (machine?.ask) return this.asking.open(this.cx, machine.ask);
    const to = machine?.command ?? jump(id);
    if (to) await send(to);
    else if (Object.hasOwn(OPENS, id)) this.show(id);
    else if (!at_once) run(/** @type {import("deckhand").ActionId} */ (id));
  }

  /** Asks before what cannot be taken back, in words that hold for whatever is there at the yes. `front`: the tab it was chosen on. */
  askFirst(id, front) {
    const { jobs, tabs } = store.getState();
    if (id === "jobs_stop_all") {
      if (jobs.items?.some((job) => job.running) === false) return toast("No job runs", "info");
      this.question = { title: "Stop all running jobs?", message: "Every job that runs now will be stopped, whatever it is at.", yes: "Stop jobs", request: { type: "job_stop" } };
    } else {
      const tab = tabs.items?.find((one) => one.id === front);
      if (tab?.kind !== "claude") return toast("“Claude: drop the waiting messages” cannot be done here now", "info");
      if (!tab.machine && tab.held_texts?.count === 0) return toast("No message waits for Claude", "info"); // (another machine's count is always 0)
      this.question = { title: "Drop the waiting messages?", message: "Every message that waits for Claude in this tab will be dropped, and not sent.", yes: "Drop messages", request: { type: "claude_held", tab_id: front, op: "drop" } };
    }
    this.sure.open();
  }

  /** Shows a project's files, or a folder's that is no project, in the IDE. */
  chooseToBrowse(id, cx) {
    // the Mac's chooser is the click's own to ask for: before anything is waited for
    if (id === BROWSE) chooseFolder(cx, (path) => void this.browse(path));
    void this.closed("folder_open");
    const [, kind, path] = /^(browse|folder):(.*)$/s.exec(id) ?? [];
    if (kind === "browse") setUi({ ...OPENS.show_files, ide_root: path });
    else if (kind === "folder") void this.browse(path);
  }

  /** The core remembers the folder, and says where it belongs. */
  async browse(path) {
    if ((await send({ type: "open_workspace", path })).ok) setUi({ ...OPENS.show_files, ide_root: null });
  }

  // ---- a new session ----

  edited(cx) {
    this.layers.new_menu_open.set_dirty(this.isDraft());
    cx.notify();
  }

  isDraft() {
    return [this.folder, this.title, this.prompt, this.address].some((state) => state.value().trim() !== "");
  }

  picked() {
    return this.harness || defaultHarness(this.settings.value);
  }

  enteringPath() {
    return this.addingPath || this.folder.value() !== "" || !this.project.value();
  }

  focusField() {
    if (this.enteringPath()) this.folder.focus();
    else if (this.picked() === "browser") this.address.focus();
    else if (canTell(this.picked())) this.title.focus();
    // Shell and Antigravity have no text field. The modal keeps the keyboard.
  }

  request() {
    if (this.enteringPath() || this.adding) return null;
    return launch(store.getState(), Number(this.project.value()), this.picked(), this.address.value().trim());
  }

  /** Adds a folder as a project; whether it is one now. */
  async add(path) {
    const { ok, created_id } = await send({ type: "add_project", cwd: path });
    return ok ? created_id : 0;
  }

  async addFolder() {
    const path = this.folder.value().trim();
    if (!path || this.adding || this.sending) return;
    const pending = { id: 0 };
    this.adding = pending;
    this.edited(this.cx);
    const id = await this.add(path);
    if (this.adding !== pending) return; // closed in the meantime
    if (id) {
      pending.id = id;
      this.selectAdded();
      if (this.adding === pending) this.cx.notify();
    } else {
      this.adding = null;
      this.folder.focus();
      this.cx.notify();
    }
  }

  /** The project list can arrive after the command's answer. Keep Start unavailable until both agree. */
  selectAdded() {
    const value = String(this.adding.id);
    if (!this.projects.value?.some((item) => item.value === value)) return;
    this.offer("new_menu_open", this.layers.new_menu_open);
    this.project.set_value(value);
    this.adding = null;
    this.addingPath = false;
    this.folder.set_value("");
    this.focusField();
    this.edited(this.cx);
  }

  async start() {
    const request = this.request();
    if (!request || this.sending) return;
    const [harness, title, prompt] = [this.picked(), this.title.value().trim().slice(0, TITLE_MAX), this.prompt.value().trim()];
    this.sending = true;
    this.cx.notify();
    const { ok, created_id } = await send(request);
    this.sending = false;
    this.cx.notify();
    if (!ok) return;
    this.layers.new_menu_open.commit();
    if (isTab(harness)) send({ type: "focus_session", session: request.session });
    else if (canTell(harness)) {
      const pi = harness === "pi";
      if (title || (pi && prompt)) this.starting.push({ session: created_id, harness, title, prompt: pi ? prompt : "" });
      this.introduce();
      // of another agent the core holds a prompt until it can take it
      const tab_id = this.open(created_id)?.active_tab;
      if (!pi && prompt && tab_id) await send({ type: "claude_prompt", tab_id, text: prompt });
    }
  }

  open(id) {
    return (store.getState().sessions.open ?? []).find((one) => one.id === id);
  }

  /**
   * Tells each session that can hear it by now its name, and pi its prompt: before that nothing reaches it.
   * While one cannot, this follows the sessions by itself: a `watch` would draw the view at each change.
   */
  introduce() {
    for (const one of this.starting.splice(0)) {
      const session = this.open(one.session);
      if (!session) continue; // closed again
      if (!canName(one.harness, session)) this.starting.push(one);
      else {
        const id = session.pi_session_id;
        if (one.title) send(one.harness === "pi" ? { type: "pi_rename", pi_session_id: id, name: one.title } : { type: "claude_rename", claude_session_id: id, title: one.title });
        if (one.prompt) send({ type: "pi_prompt", tab_id: session.active_tab, text: one.prompt });
      }
    }
    if (this.starting.length > 0) this.unfollow ??= store.subscribeWithSelector((s) => s.sessions.open, () => this.introduce());
    else {
      this.unfollow?.();
      this.unfollow = undefined;
    }
  }

  harnessRow([id, name, icon]) {
    const picked = this.picked() === id;
    const [tone, word] = isTab(id) ? /** @type {const} */ (["success", "Built in"]) : installed((this.settings.value.harnesses ?? []).find((one) => one.id === id));
    return Row.new()
      .spacing("sm")
      .inset("sm", "xs")
      .flex_1().flex_basis(218).min_w_0()
      .label(name)
      .selected(picked)
      .disabled(word === "Missing")
      .on_click((_, cx) => {
        this.harness = id;
        this.focusField();
        cx.notify();
      })
      .child(Icon.new(icon).ink(picked ? "accent" : "secondary"))
      .child(Text.new(name).weight(picked ? "semibold" : "normal").flex_1().min_w_0())
      .child(tone === "warning" || tone === "danger" ? StatusPill.new(tone, word) : Text.new(word).size("xs").ink("muted"));
  }

  newSession() {
    const harness = this.picked();
    const [, name] = HARNESSES.find(([id]) => id === harness);
    const request = this.request();
    const why = isTab(harness) ? "Start an agent session in this project before opening a tab." : `${name} is not installed.`;
    const path = this.enteringPath();
    const busy = this.adding !== null || this.sending;
    const project = Row.new()
      .spacing("sm")
      .child(path
        ? Input.new(this.folder).label("Folder to add").disabled(busy).flex_1().min_w_0()
        : Select.new(this.project).label("Project").flex_1().min_w_0().on_change((_, cx) => cx.notify()))
      .child(
        browseButton("new-browse", (path) => {
          if (!this.layers.new_menu_open.is_open() || this.adding || this.sending) return;
          this.folder.set_value(path);
          void this.addFolder();
        }).disabled(busy),
      )
      .when(!!this.project.value(), (row) => row.child(Button.new("new-path").label(path ? "Use existing" : "Add by path").variant("ghost").disabled(busy).on_click((_, cx) => {
        this.addingPath = !path;
        this.folder.set_value("");
        this.focusField();
        this.edited(cx);
      })));
    const form = FormModal.new(this.layers.new_menu_open, "New session")
      .width(560)
      .submit_label(path ? "Add folder" : isTab(harness) ? `Open ${name}` : `Start ${name}`)
      .submit_disabled(path ? !this.folder.value().trim() : !request)
      .submitting(busy)
      .on_submit(() => void (path ? this.addFolder() : this.start()))
      .on_close((_, cx) => {
        for (const state of [this.folder, this.title, this.prompt, this.address]) state.set_value("");
        this.harness = "";
        this.addingPath = false;
        this.adding = null;
        this.closed("new_menu_open");
        cx.notify();
      });
    if (path) return form.child(field("Project folder", project, this.adding?.id
      ? Row.new().spacing("sm").flex_wrap()
          .child(hint("Waiting for the project to appear. Check that the folder is available.", "warning"))
          .child(Button.new("new-stop-waiting").label("Stop waiting").on_click((_, cx) => {
            this.adding = null;
            this.folder.focus();
            this.edited(cx);
          }))
      : hint("Press Enter to add the folder, then choose how to start.")));
    return form
      .child(
        Stack.new().spacing("sm")
          .child(field("Project", project))
          .child(field("Start with", Row.new().spacing("xs").flex_wrap().children(HARNESSES.map((one) => this.harnessRow(one))))),
      )
      .when(this.elsewhere !== "", (form) => form.child(hint(this.elsewhere, "warning")))
      .when(!request, (form) => form.child(hint(why, "warning")))
      .when(harness === "browser", (form) => form.child(field("Address", Input.new(this.address).label("Address"), hint("Empty: a blank tab."))))
      .when(canTell(harness), (form) => form.child(field("Title", Input.new(this.title).label("Title"))).child(field("Prompt", TextArea.new(this.prompt).label("Prompt").height(72), hint("Sent when the agent is ready. Optional."))));
  }

  // ---- the first run, and the setup checklist ----

  send(request) {
    return send(request);
  }

  /** Has the core look for the agents again: it does for a focus on its setup, which closing this gives back. */
  async checkAgain() {
    await Promise.all([send({ type: "rescan" }), send({ type: "set_focus", widget: "setup" })]);
    void this.readPlan(true);
  }

  /** Whether an install or an update runs there: Setup stays until it ended. */
  installs() {
    return this.run.value.status === "running";
  }

  /** Told, the core opens it by itself no more, and what was typed in it goes. It refuses, and says why, while an install runs there: then it stays. */
  async setupClosed() {
    const { ok } = await send({ type: "setup_sheet", open: false });
    if (ok) for (const folder of [this.welcomeFolder, this.mainFolder]) folder.set_value("");
    else if (this.installs()) setUi({ welcome_open: true });
  }

  /**
   * What the core would run for the agents, while Setup is there. It may take a press only as it happens, so it
   * is known before one. The core looks for them once Setup is open, and has none until then: it is asked a few times.
   */
  async readPlan(again = false) {
    const now = this.shown.welcome ? [this.settings.value, this.run.value] : null;
    if (!again && same(now, this.planned)) return;
    this.planned = now;
    if (!now) return setUi({ setup_plan: null });
    for (const wait of PLAN_WAITS) {
      if (wait > 0) await new Promise((done) => this.cx.timer.after(wait, done));
      if (this.planned !== now) return;
      const { data } = await command({ type: "get_state" });
      if (this.planned !== now) return;
      const plan = data?.focus?.agents ?? [];
      if (plan.length === 0) continue;
      setUi({ setup_plan: plan });
      // (one that it still looks for has no command yet, whatever the settings say of it by now)
      if (!plan.some((it) => it.state === "unchecked")) return;
    }
  }

  /** Has the core install or update an agent, or close what that said (setup.js). Refused, its list is another by now. */
  async install(asked) {
    const { ok } = await command(/** @type {any} */ ({ type: "harness_install", ...asked }));
    if (!ok) void this.readPlan(true);
  }

  /** Keeps jobs, memory, Atlas and chats in a folder, which is made if it is not there. Whether it could. */
  async useMainFolder(path) {
    const { ok } = await send({ type: "set_home_dir", path, create: true });
    if (ok) this.mainFolder.set_value("");
    return ok;
  }

  /** What was typed and not saved yet: the main folder, then a project. */
  async finish(home, path) {
    if (home && !(await this.useMainFolder(home))) return;
    if (path) await this.addFirst(path);
    else this.leaveSetup();
  }

  async addFirst(path) {
    if (!(await this.add(path))) return;
    if (this.installs() && this.welcomeFolder.value().trim() === path) this.welcomeFolder.set_value("");
    this.leaveSetup();
  }

  /** Opens a folder without making it a project. */
  async look(path) {
    if ((await send({ type: "open_workspace", path })).ok) this.leaveSetup();
  }

  /** It is done with, unless an install runs in it. */
  leaveSetup() {
    if (!this.installs()) this.layers.welcome.commit();
  }

  welcome() {
    const path = this.welcomeFolder.value().trim();
    const home = this.mainFolder.value().trim();
    const recent = (this.recent.value ?? []).filter((one) => one.path && !one.missing).slice(0, 5);
    return FormModal.new(this.layers.welcome, "Set up Deckhand")
      .width(640)
      .submit_label(path ? "Add project" : home ? "Use folder" : "Add project")
      .submit_disabled(path === "" && home === "")
      .on_submit(() => void this.finish(home, path))
      .held(this.installs())
      .when(this.installs(), (form) => form.description("Setup stays open during installation. Press Control-C in the terminal below to stop."))
      .on_close((_, cx) => {
        this.closed("welcome");
        cx.notify();
      })
      .child(
        this.run.value.term_id ? running(this) : Row.new()
          .spacing("sm")
          .align("center")
          .child(BrandMark.new().size("xl"))
          .child(Text.new("See which agents are here, choose where Deckhand keeps its files, and add a folder you work in.").ink("secondary").wrap().flex_1().min_w_0()),
      )
      .child(agents(this))
      .child(Divider.new())
      .child(mainFolder(this))
      .child(Divider.new())
      .child(
        field(
          "Project folder",
          Row.new()
            .spacing("sm")
            .child(Input.new(this.welcomeFolder).label("Folder").flex_1().min_w_0())
            .child(browseButton("welcome-browse", (path) => this.welcomeFolder.set_value(path)))
            .child(
              Button.new("welcome-open").label("Open folder").icon("folder-open").disabled(path === "").on_click(() => void this.look(path)),
            ),
          hint("Add project keeps it in the sidebar. Open folder only looks at its files."),
        ),
      )
      .when(recent.length > 0, (form) =>
        form.child(
          Section.new("Recent folders")
            .spacing("none")
            .children(
              recent.map((one) =>
                Row.new()
                  .spacing("sm")
                  .inset("sm", "xs")
                  .label(`Add ${one.label}`)
                  .on_click(() => void this.addFirst(one.path))
                  .child(Icon.new("folder").size("sm").ink("muted"))
                  .child(Text.new(one.label).flex_none())
                  .child(Text.new(one.path).size("sm").ink("muted").flex_1().min_w_0().truncate()),
              ),
            ),
        ),
      );
  }

  render() {
    Promise.resolve().then(() => this.sync());
    const { palette_open, quick_open, folder_open } = this.layers;
    // The title stays above the columns and below dialogs, regardless of which pages are open.
    const all = Stack.new()
      .absolute().top_0().left_0()
      .when(!!this.windowTitle.value, (el) => el.child(windowTitle(this.windowTitle.value)))
      .child(this.newSession())
      .child(this.welcome())
      .child(CommandPalette.new(palette_open).on_run((id) => void this.choose("palette_open", id)))
      .child(
        CommandPalette.new(quick_open)
          .on_type((text) => this.find.type(text))
          .on_run((id) => void this.choose("quick_open", id))
          .on_aside((id) => void this.choose("quick_open", id, true)),
      )
      .child(CommandPalette.new(folder_open).on_run((id, cx) => this.chooseToBrowse(id, cx)))
      .child(this.asking.draw());
    if (this.question) {
      const { title, message, yes, request } = this.question;
      all.child(ConfirmModal.new(this.sure, title, message).confirm_label(yes).danger().on_confirm(() => void send(request)));
    }
    return this.switcher.value ? all.child(switcher(this.switcher.value)) : all;
  }
}
