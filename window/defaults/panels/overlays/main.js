// What opens over the window: the command palette, ⌘P (find.js), the new session form and the first run's
// welcome. The `ui` slice says which is open; closed, each draws nothing and takes no click.

import { View } from "gpui-kit";
import {
  BrandMark, Button, CommandPalette, ConfirmModal, Divider, FormModal, Icon, Input, InputState, OverlayState, PaletteState, Row, Section, Select, SelectState, Stack, StatusPill, Text, TextArea, TextAreaState,
} from "deckhand-ui";
import { command, run, setUi, toast, watch } from "deckhand";
import { shallow, store } from "../../lib/store.js";
import { harnessIcon } from "../../lib/words.js";
import { browseButton, chooseFolder } from "../modals/folder.js";
import { Ask, may } from "../modals/parts.js";
import { follow } from "../sidebar/act.js";
import { windowTitle } from "../sidebar/title.js";
import { Find } from "./find.js";
import { machineRows, repair, repairable } from "./machines.js";
import {
  BROWSE, CHATS, OPENS, TABS, canTell, defaultHarness, folderItems, hostSession, installed, isOffline, isTab, jump, launch, machineOf, opensFor, paletteItems, projectsOf, recentFolders, startsIn, versionsOf, went, whyNot,
} from "./model.js";
import { switcher, switcherOf } from "./recent.js";
import { agents, isWhole, mainFolder, running, runOf } from "./setup.js";

/** @typedef {import("../../lib/store.js").DeckhandState} State */
/** @typedef {import("../../lib/protocol.gen.js").StartRow} StartRow */
/** @typedef {import("../../lib/protocol.gen.js").TabId} TabId */
/** @typedef {import("../../lib/protocol.gen.js").AgentInstall} AgentInstall */

/** How long a session's name may be. */
const TITLE_MAX = 80;
const OFFLINE = "Deckhand is not connected. What you typed stays here.";

/**
 * Sends a command, and says why it wasn't done. What the user has to agree to first Deckhand asks itself.
 * A handler that calls this answers nothing (`void`): the window refuses a promise from one.
 * @template {import("../../lib/store.js").PanelCommandName} T
 * @param {import("../../lib/store.js").PanelCommand<T>} request
 */
async function send(request) {
  const ended = await command(request);
  const why = whyNot(ended);
  if (why) toast(why, ended.end === "refused" ? "danger" : "warning");
  return ended;
}

/** The items of a list are made anew every time: the same words are the same list. */
const same = (a, b) => a === b || JSON.stringify(a) === JSON.stringify(b);

/** Whether `ui` wants a layer open. The window sets `welcome_open` when the core opens "Set up Deckhand…", as it does on the first run. */
const wants = (/** @type {State} */ state, /** @type {string} */ name) => state.ui[name === "welcome" ? "welcome_open" : name] === true;

/** Whether the window opened it at once, and the core was asked and has not answered yet. */
const isPending = (name) => store.getState().ui[`${name}_pending`] === true;

/** @param {string} text @param {"muted" | "warning"} ink */
const hint = (text, ink = "muted") => Text.new(text).size("sm").ink(ink).wrap();
const field = (label, control, help) => Stack.new().spacing("xs").child(Text.new(label).weight("medium")).child(control).when(help !== undefined, (stack) => stack.child(help));

export default class Overlays extends View {
  init(_, cx) {
    this.cx = cx; // good across an `await`, which a handler's is not

    this.find = new Find(send);
    this.asking = new Ask(); // what a machine's row asks for
    this.sure = OverlayState.new("modal");
    /** What `sure` asks, and what is done at the yes. @type {{ title: string, message: string, yes: string, act: () => void } | null} */
    this.question = null;
    /** The machine it asks about instead, to pair it again: by how that is while it asks (`questionNow`). @type {import("./machines.js").MachineRow["machine"] | ""} */
    this.repairing = "";
    const canRepair = (s, id) => {
      const one = repairable(s.views, id);
      return one && may({ offline: isOffline(s.ui), actions: s.views.actions }, "machine.repair") ? one : null;
    };
    this.canRepair = canRepair;
    follow((s) => (this.repairing && !canRepair(s, this.repairing) ? Symbol() : null), (gone) => {
      if (!gone) return;
      this.repairing = "";
      this.sure.dismiss();
    });
    // each by the field of `ui` that opens it
    this.layers = {
      palette_open: PaletteState.new(),
      quick_open: this.find.state,
      folder_open: PaletteState.new("Open a project or a folder"),
      new_menu_open: OverlayState.new("modal"),
      welcome: OverlayState.new("modal"),
    };
    /** @type {Record<string, boolean>} */
    this.shown = {}; // those this has opened and not seen closed
    this.seen = { left: undefined, explorer: false, ide: false }; // at the last sync()
    this.asked = false; // for the core's Files tab, which is not on yet
    // This is always on screen: what only a layer needs is watched while that layer is open, and is one
    // and the same value while it is not. Else every step of every agent would draw this again.
    this.wanted = watch((s) => [...Object.keys(this.layers).filter((name) => wants(s, name)), s.ui.quick_open_text, JSON.stringify(s.ui.welcome_folder), !!s.views.settings?.setup].join());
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
    this.focus = watch(({ views: { navigation } }) => {
      const now = opensFor(navigation?.focus) || (navigation?.focus === "project_search" ? "project_search" : "");
      if (now !== had) this.asks = had = now;
      return now;
    });
    this.windowTitle = watch(({ ui, views }) => ui.traffic_lights && !ui.kit_gallery ? {
      open: views.navigation?.left_open === true,
      unread: views.notifications?.unread ?? 0, approvals: views.attention?.mail ?? 0,
    } : null, shallow);
    this.leftTab = watch((s) => s.views.desk?.left_tab);
    this.explorer = watch((s) => s.ui.ide_open === true && (s.ui.ide_tab ?? "explorer") === "explorer");
    this.ideOpen = watch((s) => s.ui.ide_open === true);

    this.offline = watch((s) => Object.keys(this.layers).some((name) => wants(s, name)) && isOffline(s.ui));

    // a new session
    this.on = ""; // the project the form was opened on: it stays among the choices
    this.visit = 0; // counts how often the form was open: an answer is for the one that asked
    this.projects = watch(({ ui, views }) => {
      if (!ui.new_menu_open) return null;
      const chats = views.settings?.folders.find((one) => one.folder === "chats")?.path;
      return [
        ...projectsOf(views, this.on || views.desk?.project).map(({ project, name, folder }) => ({ value: /** @type {string} */ (project), label: `${name} · ${folder}` })),
        { value: CHATS, label: ["Chats", chats].filter(Boolean).join(" · ") },
      ];
    }, same);
    this.starts = watch((s) => (wants(s, "new_menu_open") || wants(s, "welcome") ? s.views.start : null));
    this.versions = watch((s) => (wants(s, "new_menu_open") || wants(s, "welcome") ? versionsOf(s.views) : null), same);
    this.sessions = watch((s) => (wants(s, "new_menu_open") ? s.views.sessions : null)); // request() looks for one to open a tab in
    /** The install that Setup shows, and the main folder that was chosen. */
    this.run = watch((s) => (wants(s, "welcome") ? runOf(s) : null), shallow);
    this.home = watch((s) => (wants(s, "welcome") ? s.views.settings?.folders.find((one) => one.folder === "main")?.path ?? "" : ""));
    this.recent = watch((s) => (wants(s, "welcome") ? recentFolders(s.views) : null), same);
    this.project = SelectState.new([]);
    this.harness = ""; // "": the default
    this.folder = InputState.new("~/code/project");
    this.addingPath = false;
    /** The folder that was sent, with its project id once the core answers. @type {{ path: string, id: string } | null} */
    this.adding = null;
    this.title = InputState.new("Named by the agent");
    this.prompt = TextAreaState.new("What should the agent do?");
    this.address = InputState.new("localhost:3000");
    for (const state of [this.folder, this.title, this.prompt, this.address]) state.on("change", (_, cx) => this.edited(cx));
    this.elsewhere = ""; // why the form is not on the project that is selected
    this.sending = false;

    this.welcomeFolder = InputState.new("~/code/project");
    this.welcomeFolder.on("change", (_, cx) => cx.notify());
    this.mainFolder = InputState.new("/Users/you/Deckhand");
    this.mainFolder.on("change", (_, cx) => cx.notify());
    this.chatsFolder = InputState.new("Chats folder");
    this.chatsFolder.on("change", (_, cx) => cx.notify());
    this.setupWasOpen = false;
    this.offeredFolder = { path: "", why: "" }; // what the core found to be the main folder
  }

  // ---- opening and closing ----

  /** Brings the layers, and the core's side of them, to what `ui` and the core say. After each draw: a draw changes nothing. */
  sync() {
    const setup = store.getState().views.settings?.setup;
    if (setup && !this.setupWasOpen) {
      this.setupWasOpen = true;
      setUi({ welcome_open: true, ...(setup.suggestion && { welcome_folder: { path: setup.suggestion, why: "" } }) });
    } else if (!setup) this.setupWasOpen = false;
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
    if (!ide && left === "files" && was.ide) void send({ type: "view.left_tab", tab: "sessions", keep_layout: true });
    else if (!ide && left === "files" && was.left !== "files") setUi(OPENS.show_files); // (the keyboard is the file's that was opened)

    for (const [name, state] of Object.entries(this.layers)) {
      if (this.shown[name] && !state.is_open()) this.closed(name); // by Escape, or a click beside it
      const wanted = wants(store.getState(), name);
      if (wanted) this.offer(name, state);
      if (wanted && !this.shown[name]) {
        this.shown[name] = true;
        state.open();
        if (name === "welcome") {
          const chosen = store.getState().views.settings?.folders.find((one) => one.folder === "chats" && one.chosen);
          if (chosen && !this.chatsFolder.value()) this.chatsFolder.set_value(chosen.path);
        }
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
        else this.find.syncOffline(this.offline.value);
        if (text) setUi({ quick_open_text: null });
      }
    }
    if (this.adding?.id) this.selectAdded();
  }

  /** Opens a part of the window. The project's files and its search take the keyboard every time they are asked for, open or not: `ide_search_focus` counts. */
  show(id) {
    const again = id === "search_project" ? { ide_search_focus: Number(store.getState().ui.ide_search_focus ?? 0) + 1 } : id === "show_files" ? { explorer_ask: { what: "focus" } } : {};
    setUi({ ...OPENS[id], ...again });
    if (id === "answer_action_item" && !store.getState().views.navigation?.right_open) void send({ type: "view.layout", right_open: true }); // the Inspector has it
  }

  /** What a layer has to choose from, when that is not what it has. */
  offer(name, state) {
    const items = name === "new_menu_open" ? this.projects.value : this.items[name]?.value;
    if (!items || same(items, this.offered[name])) return;
    const opening = !this.offered[name];
    this.offered[name] = items;
    if (name !== "new_menu_open") {
      // chunked like find.js so offline rows with many sessions never hit gpui-shell's 1,024-key limit
      const AT_ONCE = 100;
      state.set_items(items.slice(0, AT_ONCE));
      for (let i = AT_ONCE; i < items.length; i += AT_ONCE) state.append(items.slice(i, i + AT_ONCE));
      return;
    }
    // the form opens on the project the sidebar is on, with the agent that would start there; both stay while it is open
    const { views } = store.getState();
    const on = views.projects?.[views.desk?.project];
    const chat = views.navigation?.focus === "picker:new_chat";
    if (opening) this.elsewhere = !chat && on && machineOf(on.project) ? `“${on.name}” is on another machine, and this starts on this Mac. The + beside it in the Bridge starts a session there.` : "";
    if (opening) this.on = views.desk?.project ?? "";
    const chosen = opening ? (chat ? CHATS : this.on) : this.project.value();
    this.project.set_options(items);
    const value = items.some((one) => one.value === chosen) ? chosen : opening ? items[0]?.value : "";
    this.project.set_value(value ?? "");
    if (opening) this.harness = this.ready();
  }

  /** A layer is gone: so is its field, and the core's focus on it. Resolves when the core knows. */
  closed(name) {
    this.shown[name] = false;
    delete this.offered[name];
    if (name === "quick_open") this.find.close();
    if (name === "new_menu_open") {
      this.on = "";
      this.visit++;
      this.addingPath = false;
      this.adding = null;
    }
    const pending = isPending(name);
    setUi({ [name === "welcome" ? "welcome_open" : name]: null, ...(pending && { [`${name}_pending`]: null }) });
    if (name === "welcome") return this.setupClosed();
    return this.release(name, pending);
  }

  /** Gives the core's focus back, unless something else has it by now. `pending`: the core was asked for it, and has not said so yet. */
  async release(name, pending = false) {
    if (pending) this.leaving = name;
    if (pending || this.focus.value === name) await send({ type: "view.focus", widget: "" });
    if (pending) this.leaving = "";
  }

  /** Runs what was chosen, once the palette's focus is given back: an action may take it again. */
  async choose(name, id, aside = false) {
    const front = store.getState().views.desk?.tab;
    const go = name === "quick_open" && this.find.chosen(id, aside);
    // (the window's BY_HAND: the press's own to ask for, before anything is waited for)
    const at_once = ["undo_replace", "restart_session_holder"].includes(id);
    if (at_once) run(id);
    await this.closed(name);
    if (go) return void (await go());
    if (id === "new_chat") return this.newChat();
    if (id === "new_session") return this.newSession();
    if (id === "jobs_stop_all" || id === "claude_held_drop") return this.askFirst(id, front);
    const machine = machineRows(store.getState()).find((one) => one.id === id)?.does;
    if (machine?.ask) return this.asking.open(this.cx, machine.ask);
    if (machine?.command) return void (await send(machine.command));
    if (machine?.repair) return this.askRepair(machine.repair);
    const to = jump(id);
    if (to) await send(to);
    else if (Object.hasOwn(OPENS, id)) this.show(id);
    else if (!at_once) run(/** @type {import("deckhand").ActionId} */ (id));
  }

  /** Asks before what cannot be taken back. `front`: the tab it was chosen on. @param {string} id @param {TabId | undefined} front */
  askFirst(id, front) {
    const { jobs, tabs } = store.getState().views;
    if (id === "jobs_stop_all") {
      if (jobs && !jobs.jobs.some((job) => job.current)) return toast("No job runs", "info");
      this.question = { title: "Stop all running jobs?", message: "Every job that runs now will be stopped, whatever it is at.", yes: "Stop jobs", act: () => void send({ type: "job.stop", which: { all: true } }) };
    } else {
      const shows = tabs?.[front]?.shows;
      if (shows?.kind !== "agent") return toast("“Claude: drop the waiting messages” cannot be done here now", "info");
      const { agent, held, held_revision: revision } = shows;
      if (!held?.length || revision === undefined) return toast("No message waits for Claude", "info");
      // (of the list as it is now: with another message in it by the yes, the core drops none)
      this.question = { title: "Drop the waiting messages?", message: "Every message that waits for Claude in this tab will be dropped, and not sent.", yes: "Drop messages", act: () => void send({ type: "agent.held", agent, action: "drop_all", revision }) };
    }
    this.sure.open();
  }

  /** Asks before a machine is trusted by another key. @param {import("./machines.js").MachineRow["machine"]} machine */
  askRepair(machine) {
    this.repairing = machine;
    this.sure.open();
  }

  /** What `sure` asks now. */
  questionNow() {
    if (!this.repairing) return this.question;
    const one = this.canRepair(store.getState(), this.repairing);
    if (!one) return null;
    const { command, ...question } = repair(one);
    const act = () => {
      if (this.canRepair(store.getState(), one.machine)) void send(command);
    };
    return { ...question, act };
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
    if (went(await send({ type: "workspace.open", path }))) setUi({ ...OPENS.show_files, ide_root: null });
  }

  // ---- a new session ----

  edited(cx) {
    this.layers.new_menu_open.set_dirty(this.isDraft());
    cx.notify();
  }

  isDraft() {
    return [this.folder, this.title, this.prompt, this.address].some((state) => state.value().trim() !== "");
  }

  /** Where it would start: a project's id, or `CHATS`. */
  place() {
    return this.project.value() ?? "";
  }

  rows() {
    return startsIn(store.getState().views, this.place());
  }

  /** The agent that would start there by itself; "" while none is ready. */
  ready() {
    const rows = this.rows();
    const harness = defaultHarness(rows, store.getState().views.start?.last);
    return rows.some((one) => one.harness === harness && one.state === "ready") ? harness : "";
  }

  picked() {
    const rows = this.rows();
    return isTab(this.harness) || rows.some((one) => one.harness === this.harness) ? this.harness : defaultHarness(rows, store.getState().views.start?.last);
  }

  enteringPath() {
    return this.addingPath || this.folder.value() !== "" || !this.projects.value?.length;
  }

  focusField() {
    if (this.enteringPath()) this.folder.focus();
    else if (this.picked() === "browser") this.address.focus();
    else if (canTell(this.picked())) this.title.focus();
    // Shell and Antigravity have no text field. The modal keeps the keyboard.
  }

  /** What starts it, `null` while it can't: with the account and the model that are on screen. */
  request() {
    const [harness, place, { views }] = [this.picked(), this.place(), store.getState()];
    if (!place || this.enteringPath() || this.adding || this.offline.value) return null;
    if (isTab(harness)) {
      const session = hostSession(views, place);
      if (!session) return null;
      return harness === "shell" ? { type: /** @type {const} */ ("shell.open"), session } : { type: /** @type {const} */ ("browser.open"), session, url: this.address.value().trim() || "about:blank" };
    }
    const row = this.rows().find((one) => one.harness === harness);
    if (row?.state !== "ready") return null;
    const [title, prompt] = canTell(harness) ? [this.title.value().trim().slice(0, TITLE_MAX), this.prompt.value().trim()] : [];
    return launch(views, place, row, { ...(title && { title }), ...(prompt && { prompt }) });
  }

  /** Adds a folder as a project; its id, once it is one. @param {string} path */
  async add(path) {
    const ended = await send({ type: "project.add", what: { kind: "folder", folder: path } });
    return ended.end === "ok" ? ended.reply.project : "";
  }

  async addFolder() {
    const path = this.folder.value().trim();
    if (!path || this.adding || this.sending || this.offline.value) return;
    const pending = { path, id: "" };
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
    const { id: value, path } = this.adding;
    if (!this.projects.value?.some((item) => item.value === value)) return;
    this.offer("new_menu_open", this.layers.new_menu_open);
    this.project.set_value(value);
    this.adding = null;
    this.addingPath = false;
    if (this.folder.value().trim() === path) this.folder.set_value("");
    this.focusField();
    this.edited(this.cx);
  }

  async start() {
    const request = this.request();
    if (!request || this.sending) return;
    const { visit } = this;
    this.sending = true;
    this.cx.notify();
    const ended = await send(request);
    this.sending = false;
    this.cx.notify();
    if (!went(ended)) return;
    if (visit === this.visit) this.layers.new_menu_open.commit();
    if ("session" in request) void send({ type: "session.focus", session: request.session });
    else this.warn(ended);
  }

  /** What an agent that started could not have as it was asked for. @param {import("../../lib/store.js").Ended} ended */
  warn(ended) {
    if (ended.end === "ok" && "warnings" in ended.reply) for (const one of ended.reply.warnings ?? []) toast(one, "warning");
  }

  /** Starts the agent that was used last, or the first that is ready, without the form. @param {string} place */
  async startIn(place) {
    const { views } = store.getState();
    const rows = startsIn(views, place);
    const row = rows.find((one) => one.harness === defaultHarness(rows, views.start?.last));
    if (row?.state !== "ready") return toast(place === CHATS ? "No agent is installed for a chat" : "No agent is ready to start there", "danger");
    this.warn(await send(launch(views, place, row)));
  }

  newChat() {
    return this.startIn(CHATS);
  }

  /** On the project that is selected: with the form, or on the project's own machine. */
  newSession() {
    const { desk } = store.getState().views;
    if (desk?.project && machineOf(desk.project)) return this.startIn(desk.project);
    setUi({ new_menu_open: true });
  }

  /** @param {string} id @param {string} name @param {StartRow} [row] an agent's; without one it is a tab */
  harnessRow(id, name, row) {
    const picked = this.picked() === id;
    const [tone, word] = row ? installed(row, this.versions.value?.[id]) : /** @type {const} */ (["success", "Built in"]);
    const how = [row?.account, row?.model].filter(Boolean).join(" · ");
    return Row.new()
      .spacing("sm")
      .inset("sm", "xs")
      .flex_1().flex_basis(218).min_w_0()
      .label(name)
      .selected(picked)
      .disabled(row?.state === "missing")
      .on_click((_, cx) => {
        this.harness = id;
        this.focusField();
        cx.notify();
      })
      .child(Icon.new(id === "browser" ? "browser" : harnessIcon(id)).ink(picked ? "accent" : "secondary"))
      .child(Stack.new().flex_1().min_w_0()
        .child(Text.new(name).weight(picked ? "semibold" : "normal").wrap())
        .when(how !== "", (it) => it.child(Text.new(how).size("sm").ink("muted").wrap())))
      .child(tone === "warning" || tone === "danger" ? StatusPill.new(tone, word) : Text.new(word).size("xs").ink("muted"));
  }

  form() {
    const harness = this.picked();
    const rows = this.rows();
    const row = rows.find((one) => one.harness === harness);
    const name = TABS.find(([id]) => id === harness)?.[1] ?? row?.name ?? "an agent";
    const request = this.request();
    const why = this.offline.value
      ? OFFLINE
      : !this.place() ? "Select a project or add a folder."
      : isTab(harness) ? "Start an agent session in this project before opening a tab."
      : !row || row.state === "looking" ? `Deckhand still looks for ${name}.`
      : row.state === "too_old" ? `${name} is too old for Deckhand. “Set up Deckhand…” updates it.`
      : `${name} is not installed.`;
    const path = this.enteringPath();
    const busy = this.adding !== null || this.sending;
    const { visit } = this;
    const project = Row.new()
      .spacing("sm")
      .child(path
        ? Input.new(this.folder).label("Folder to add").disabled(busy).flex_1().min_w_0()
        : Select.new(this.project).label("Project").placeholder("Select a project").flex_1().min_w_0().on_change((_, cx) => cx.notify()))
      .child(
        browseButton("new-browse", (path) => {
          if (visit !== this.visit || !this.layers.new_menu_open.is_open() || this.adding || this.sending) return;
          this.folder.set_value(path);
          void this.addFolder();
        }).disabled(busy || this.offline.value),
      )
      .when(!!this.projects.value?.length, (row) => row.child(Button.new("new-path").label(path ? "Use existing" : "Add by path").variant("ghost").disabled(busy).on_click((_, cx) => {
        this.addingPath = !path;
        this.folder.set_value("");
        this.focusField();
        this.edited(cx);
      })));
    const form = FormModal.new(this.layers.new_menu_open, "New session")
      .width(560)
      .submit_label(path ? "Add folder" : isTab(harness) ? `Open ${name}` : `Start ${name}`)
      .submit_disabled(busy || this.offline.value || (path ? !this.folder.value().trim() : !request))
      .submitting(busy)
      .on_submit(() => void (path ? this.addFolder() : this.start()))
      .on_close((_, cx) => {
        for (const state of [this.folder, this.title, this.prompt, this.address]) state.set_value("");
        this.harness = "";
        this.closed("new_menu_open");
        cx.notify();
      });
    if (path) return form.when(this.offline.value, (form) => form.child(hint(OFFLINE, "warning"))).child(field("Project folder", project, this.adding?.id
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
          .child(field("Start with", Row.new().spacing("xs").flex_wrap().children([...rows.map((row) => this.harnessRow(row.harness, row.name, row)), ...TABS.map(([id, name]) => this.harnessRow(id, name))]))),
      )
      .when(this.elsewhere !== "", (form) => form.child(hint(this.elsewhere, "warning")))
      .when(!request, (form) => form.child(hint(why, "warning")))
      .when(harness === "browser", (form) => form.child(field("Address", Input.new(this.address).label("Address"), hint("Empty: a blank tab."))))
      .when(canTell(harness), (form) => form.child(field("Title", Input.new(this.title).label("Title"))).child(field("Prompt", TextArea.new(this.prompt).label("Prompt").height(72), hint("Sent when the agent is ready. Optional."))));
  }

  // ---- the first run, and the setup checklist ----

  /** Has the core look for the agents again. */
  async checkAgain() {
    await Promise.all([send({ type: "project.rescan" }), send({ type: "setup.open", open: true })]);
  }

  /** Whether an install or an update runs there: Setup stays until it ended. */
  installs() {
    return this.run.value?.status === "running";
  }

  /** Told, the core opens it by itself no more, and what was typed in it goes. It refuses, and says why, while an install runs there: then it stays. */
  async setupClosed() {
    const ended = await send({ type: "setup.open", open: false });
    if (went(ended)) for (const folder of [this.welcomeFolder, this.mainFolder, this.chatsFolder]) folder.set_value("");
    else if (runOf(store.getState())?.status === "running" || (ended.end === "refused" && ["busy", "still_running", "not_now"].includes(ended.refusal.code))) setUi({ welcome_open: true });
  }

  /**
   * Has the core install or update an agent by the command that the user was shown, or closes what that said (setup.js).
   * @param {Omit<AgentInstall, "command"> & { command?: string }} asked
   */
  async install(asked) {
    const ended = await send({ type: "agent.install", ...asked });
    if (!went(ended)) return;
    const tab = ended.end === "ok" ? ended.reply.tab : undefined;
    setUi({ setup_run: asked.action !== "dismiss" && tab ? { harness: asked.harness, tab } : null });
  }

  /** Keeps jobs, memory, Atlas and chats in a folder, which is made if it is not there. Whether it could. */
  async useMainFolder(path, finish = false) {
    const chats = this.chatsFolder.value().trim();
    const ok = went(await send({ type: "folder.set", folder: "main", path, create: true, also: [{ folder: "chats", ...(chats && { path: chats, create: true }) }], ...(finish && { finish }) }));
    if (ok && this.mainFolder.value().trim() === path) this.mainFolder.set_value("");
    return ok;
  }

  /** What was typed and not saved yet: the main folder, then a project. */
  async finish(home, path) {
    if (home && !(await this.useMainFolder(home, true))) return;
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
    if (went(await send({ type: "workspace.open", path }))) this.leaveSetup();
  }

  /** It is done with, unless an install runs in it. */
  leaveSetup() {
    if (!this.installs()) this.layers.welcome.commit();
  }

  welcome() {
    const path = this.welcomeFolder.value().trim();
    const home = this.mainFolder.value().trim();
    const offline = this.offline.value;
    const recent = (this.recent.value ?? []).slice(0, 5);
    return FormModal.new(this.layers.welcome, "Set up Deckhand")
      .width(640)
      .submit_label(path ? "Add project" : home ? "Use folder" : "Add project")
      .submit_disabled(offline || (path === "" && home === "") || !isWhole(home) || !isWhole(this.chatsFolder.value().trim()) || (home !== "" && this.installs()))
      .on_submit(() => void this.finish(home, path))
      .held(this.installs())
      .when(this.installs(), (form) => form.description("Setup stays open during installation. Press Control-C in the terminal below to stop."))
      .on_close((_, cx) => {
        this.closed("welcome");
        cx.notify();
      })
      .child(
        this.run.value ? running(this, this.run.value) : Row.new()
          .spacing("sm")
          .align("center")
          .child(BrandMark.new().size("xl"))
          .child(Text.new("See which agents are here, choose where Deckhand keeps its files, and add a folder you work in.").ink("secondary").wrap().flex_1().min_w_0()),
      )
      .when(offline, (form) => form.child(hint(OFFLINE, "warning")))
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
              Button.new("welcome-open").label("Open folder").icon("folder-open").disabled(offline || path === "").on_click(() => void this.look(path)),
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
                  .label(`Add ${one.name}`)
                  .disabled(offline)
                  .on_click(() => void this.addFirst(one.folder))
                  .child(Icon.new("folder").size("sm").ink("muted"))
                  .child(Text.new(one.name).flex_none())
                  .child(Text.new(one.folder).size("sm").ink("muted").flex_1().min_w_0().truncate()),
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
      .child(this.form())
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
    const question = this.questionNow();
    if (question) {
      const { title, message, yes, act } = question;
      all.child(ConfirmModal.new(this.sure, title, message).confirm_label(yes).danger().on_confirm(act).on_close(() => void (this.repairing = "")));
    }
    return this.switcher.value ? all.child(switcher(this.switcher.value)) : all;
  }
}
