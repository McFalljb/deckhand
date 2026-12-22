// What opens over the window: the command palette, Quick Open, the new session form and the first run's
// welcome. The `ui` slice says which is open; closed, each draws nothing and takes no click.

import { View } from "gpui-kit";
import {
  BrandMark, Button, CommandPalette, Divider, FormModal, Icon, Input, InputState, OverlayState, PaletteState, Row, ScrollArea, Section, Select, SelectState, Stack, StatusPill, Text, TextArea, TextAreaState,
} from "deckhand-ui";
import { command, run, setUi, toast, watch } from "deckhand";
import { shallow, store } from "../../lib/store.js";
import { browseButton, chooseFolder } from "../modals/folder.js";
import { BROWSE, HARNESSES, OPENS, canName, canTell, defaultHarness, findPlan, folderItems, installed, isFirstRun, isTab, jump, launch, lineTab, opensFor, paletteItems, projectsOf, quickItems } from "./model.js";
import { agents, mainFolder } from "./setup.js";

/** A session's name, as the core takes it. */
const TITLE_MAX = 80;
/** After the last key, before the core is asked for files; and before it is asked again while it still reads them. */
const TYPING = 150;
const READING = 400;
const FOUND_MAX = 50;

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

/** Whether `ui`, or for the welcome the core's word too, wants a layer open. The window sets `welcome_open` for "Set up Deckhand…". */
const wants = (state, name) => (name === "welcome" ? state.ui.welcome_open === true || isFirstRun(state) : state.ui[name] === true);

/** The settings while nothing that shows them is open: always this one, so no change of them draws. */
const NO_SETTINGS = Object.freeze({ harnesses: undefined, last_harness: undefined, home: undefined });

/** The main folder, as the core's registry of settings has it. */
const homeOf = (settings) => settings.items?.find((one) => one.id === "main_folder")?.value || "";

/** @type {{ text: string, root: string, paths: string[], more: boolean, loading: boolean }} */
const NOTHING_FOUND = Object.freeze({ text: "", root: "", paths: [], more: false, loading: false });

/** @param {string} text @param {"muted" | "warning"} ink */
const hint = (text, ink = "muted") => Text.new(text).size("sm").ink(ink).wrap();
const field = (label, control, help) => Stack.new().spacing("xs").child(Text.new(label).weight("medium")).child(control).when(help !== undefined, (stack) => stack.child(help));

export default class Overlays extends View {
  init(_, cx) {
    this.cx = cx; // good across an `await`, which a handler's is not

    // each by the field of `ui` that opens it
    this.layers = {
      palette_open: PaletteState.new(),
      quick_open: PaletteState.new(),
      folder_open: PaletteState.new("Open a project or a folder"),
      find_open: OverlayState.new("modal"),
      new_menu_open: OverlayState.new("modal"),
      welcome: OverlayState.new("modal"),
    };
    this.shown = {}; // those this has opened and not seen closed
    this.seen = { focus: "", left: undefined, explorer: false, ide: false }; // at the last sync()
    this.asked = false; // for the core's Files tab, which is not on yet
    // This is always on screen: what only a layer needs is watched while that layer is open, and is one
    // and the same value while it is not. Else every step of every agent would draw this again.
    this.wanted = watch((s) => Object.keys(this.layers).filter((name) => wants(s, name)).join());
    this.items = {
      palette_open: watch((s) => (s.ui.palette_open ? paletteItems(s) : null), same),
      quick_open: watch((s) => (s.ui.quick_open ? quickItems(s) : null), same),
      folder_open: watch((s) => (s.ui.folder_open ? folderItems(s) : null), same),
    };
    this.offered = {};

    // what the core has moved: a shortcut, a menu item, the sidebar
    this.focus = watch((s) => opensFor(s.navigation.focus_widget, s.navigation.focus_target) || (s.navigation.focus_widget === "project_search" ? "project_search" : ""));
    this.leftTab = watch((s) => s.desk.left_tab);
    this.explorer = watch((s) => s.ui.ide_open === true && (s.ui.ide_tab ?? "explorer") === "explorer");
    this.ideOpen = watch((s) => s.ui.ide_open === true);

    // a file by its name, and a line
    this.files = watch((s) => (s.ui.find_open ? { root: s.files?.root ?? "", tab: lineTab(s) } : null), shallow);
    this.query = InputState.new("src/main.rs, main.rs:120 or :120");
    this.query.on("change", (_, cx) => this.lookUp(cx));
    /** What the core found for `text`: an answer to an older one is dropped. */
    this.found = NOTHING_FOUND;
    this.findGen = 0;
    /** The checkout `found` is of, as `sync` last saw it. @type {string | undefined} */
    this.findRoot = undefined;
    this.typing = undefined;

    // a new session
    this.projects = watch((s) => (s.ui.new_menu_open ? projectsOf(s.workspaces).map((one) => ({ value: String(one.id), label: one.cwd ? `${one.display ?? one.label} · ${one.cwd}` : one.display ?? one.label })) : null), same);
    this.settings = watch((s) => (wants(s, "new_menu_open") || wants(s, "welcome") ? { harnesses: s.settings.harnesses, last_harness: s.settings.last_harness, home: homeOf(s.settings) } : NO_SETTINGS), shallow);
    this.sessions = watch((s) => (wants(s, "new_menu_open") ? s.sessions.open : null)); // request() looks for one to open a tab in
    this.recent = watch((s) => (wants(s, "welcome") ? s.workspaces.recent_folders : null));
    this.project = SelectState.new([]);
    this.harness = ""; // "": the default
    this.folder = InputState.new("~/code/project");
    this.title = InputState.new("Named by the agent");
    this.prompt = TextAreaState.new("What should the agent do?");
    this.address = InputState.new("localhost:3000");
    for (const state of [this.folder, this.title, this.prompt, this.address]) state.on("change", (_, cx) => this.edited(cx));
    this.sending = false;
    /** The sessions that started and are still to be told their name, and pi its prompt: `{ session, harness, title, prompt }`. */
    this.starting = [];
    this.unfollow = undefined; // ends the wait for them

    this.welcomeFolder = InputState.new("~/code/project");
    this.welcomeFolder.on("change", (_, cx) => cx.notify());
    this.mainFolder = InputState.new("~/Deckhand");
    this.mainFolder.on("change", (_, cx) => cx.notify());
  }

  // ---- opening and closing ----

  /** Brings the layers, and the core's side of them, to what `ui` and the core say. After each draw: a draw changes nothing. */
  sync() {
    const was = this.seen;
    this.seen = { focus: this.focus.value, left: this.leftTab.value, explorer: this.explorer.value, ide: this.ideOpen.value };
    const { focus, left, explorer, ide } = this.seen;

    if (focus !== was.focus && focus === "project_search") {
      this.show("search_project");
      this.release(focus);
    } else if (focus !== was.focus && focus) setUi({ [focus]: true });

    // The Explorer drawer lists files on its own so opening it never pulls Work off the session's
    // panes. When a shortcut or menu turns the core's Files tab on, show the Explorer; closing the
    // drawer while Files is active returns to sessions.
    if (!ide && left === "files" && was.ide) send({ type: "set_left_tab", tab: "sessions", keep_layout: true });
    else if (!ide && left === "files" && was.left !== "files") setUi(OPENS.show_files);

    const root = this.files.value?.root;
    if (root !== this.findRoot) {
      this.findRoot = root;
      this.found = NOTHING_FOUND; // another checkout's
      if (this.query.value()) this.lookUp(this.cx);
    }

    for (const [name, state] of Object.entries(this.layers)) {
      if (this.shown[name] && !state.is_open()) this.closed(name); // by Escape, or a click beside it
      const wanted = wants(store.getState(), name);
      if (wanted) this.offer(name, state);
      if (wanted && !this.shown[name]) {
        this.shown[name] = true;
        state.open();
        if (name === "find_open") this.query.focus();
        // the core lists the project's files for a palette of its own
        if (name === "quick_open" && this.focus.value !== "quick_open") send({ type: "set_focus", widget: "palette:open_file" });
      } else if (!wanted && this.shown[name]) {
        // a palette closes by the user alone, and a draft asks them first: until then it is still open
        const asks = !("close" in state) || (name === "new_menu_open" && this.isDraft());
        if (asks) setUi({ [name]: true });
        if ("close" in state) asks ? state.close() : state.dismiss();
      }
    }
  }

  /** Opens a part of the window. The project's search takes the keyboard every time it is asked for, open or not: `ide_search_focus` counts. */
  show(id) {
    const again = id === "search_project" ? { ide_search_focus: Number(store.getState().ui.ide_search_focus ?? 0) + 1 } : {};
    setUi({ ...OPENS[id], ...again });
  }

  /** What a layer has to choose from, when that is not what it has. */
  offer(name, state) {
    const items = name === "new_menu_open" ? this.projects.value : this.items[name]?.value;
    if (!items || same(items, this.offered[name])) return;
    const opening = !this.offered[name];
    this.offered[name] = items;
    if (name !== "new_menu_open") return state.set_items(items);
    // the form opens on the project the sidebar is on; what is picked in it stays while it is open
    const chosen = opening ? String(store.getState().workspaces.selected) : this.project.value();
    this.project.set_options(items);
    const value = items.some((one) => one.value === chosen) ? chosen : items[0]?.value;
    if (value) this.project.set_value(value);
  }

  /** A layer is gone: so is its field, and the core's focus on it. Resolves when the core knows. */
  closed(name) {
    this.shown[name] = false;
    delete this.offered[name];
    setUi(name === "welcome" ? { welcome_open: null, welcome_dismissed: true } : { [name]: null });
    // to the core the setup sheet is open until it is told
    if (name === "welcome" && store.getState().navigation.focus_widget === "setup") return send({ type: "setup_sheet", open: false });
    return this.release(name);
  }

  /** Gives the core's focus back, unless something else has it by now. */
  async release(name) {
    if (this.focus.value === name) await send({ type: "set_focus", widget: "" });
  }

  /** Runs what was chosen, once the palette's focus is given back: an action may take it again. */
  async choose(name, id) {
    await this.closed(name);
    const to = jump(id);
    if (to) await send(to);
    else if (Object.hasOwn(OPENS, id)) this.show(id);
    else run(/** @type {import("deckhand").ActionId} */ (id));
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

  // ---- a file by its name ----

  lookUp(cx) {
    this.typing?.cancel();
    const gen = ++this.findGen; // what was asked for before is no longer wanted
    const { text } = findPlan(this.query.value());
    if (!text) this.found = NOTHING_FOUND;
    else {
      const loading = text !== this.found.text;
      this.found = { ...this.found, loading };
      if (loading) this.typing = cx.timer.after(TYPING, () => void this.find(gen, text));
    }
    cx.notify();
  }

  /** The palette's own list stops at 500 files; the core looks through all of them. */
  async find(gen, text) {
    const root = this.files.value?.root;
    const { ok, data } = await send({ type: "find_files", query: text, limit: FOUND_MAX, ...(root && { root }) });
    if (gen !== this.findGen || root !== this.files.value?.root) return;
    if (ok && data?.loading) this.typing = this.cx.timer.after(READING, () => void this.find(gen, text));
    else this.found = { text, root: data?.root ?? "", paths: data?.paths ?? [], more: data?.more === true, loading: false };
    this.cx.notify();
  }

  /** Whether what was found is for the words as they are now, in the checkout that is on screen now. */
  isCurrent() {
    const { text } = findPlan(this.query.value());
    return text !== "" && text === this.found.text && this.findRoot === this.files.value?.root;
  }

  /** Goes to a file that was found, or with none to the line in the file on screen. */
  async goTo(rel) {
    if (rel && !this.isCurrent()) return;
    const { line } = findPlan(this.query.value());
    const { root } = this.found;
    const tab_id = this.files.value?.tab;
    const request = rel ? { type: "open_file", path: `${root}/${rel}`, ...(line && { line }) } : line && tab_id ? { type: "goto", tab_id, line } : null;
    const gen = this.findGen;
    if (request && (await send(request)).ok && gen === this.findGen) this.layers.find_open.commit();
  }

  finder() {
    const { text, line } = findPlan(this.query.value());
    const { paths, more, loading } = this.found;
    const current = this.isCurrent();
    const why = text ? (loading ? "Looking…" : paths.length === 0 ? "No file matches." : more ? `The first ${paths.length}: more words find the others.` : "") : line && !this.files.value?.tab ? "No file is on screen to go to a line of." : "";
    return FormModal.new(this.layers.find_open, "Go to file")
      .description("Words of its name or folder, and :120 for a line. Only :120 is a line of the file on screen.")
      .width(560)
      .submit_label(text || !line ? "Open" : `Go to line ${line}`)
      .submit_disabled(text ? !current || paths.length === 0 : !(line && this.files.value?.tab))
      .on_submit(() => void this.goTo(text ? paths[0] : ""))
      .on_close((_, cx) => {
        this.typing?.cancel();
        this.findGen++; // an answer that comes now is for nobody
        this.found = NOTHING_FOUND;
        this.query.set_value("");
        this.closed("find_open");
        cx.notify();
      })
      .child(Input.new(this.query).label("File or line").prefix(Icon.new("search").size("sm").ink("muted")))
      .when(why !== "", (form) => form.child(hint(why)))
      .when(current && paths.length > 0, (form) =>
        form.child(
          ScrollArea.new("find-results")
            .h(280)
            .children(
              paths.map((rel) =>
                Row.new()
                  .spacing("sm")
                  .inset("sm", "xs")
                  .label(`Open ${rel}`)
                  .on_click(() => void this.goTo(rel))
                  .child(Icon.new("file").size("sm").ink("muted"))
                  .child(Text.new(rel).flex_1().min_w_0().truncate()),
              ),
            ),
        ),
      );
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

  request() {
    return launch(store.getState(), Number(this.project.value()), this.picked(), this.address.value().trim());
  }

  /** Adds a folder as a project; whether it is one now. */
  async add(path) {
    const { ok, created_id } = await send({ type: "add_project", cwd: path });
    return ok ? created_id : 0;
  }

  async addFolder() {
    const id = await this.add(this.folder.value().trim());
    if (!id) return;
    this.folder.set_value("");
    this.offer("new_menu_open", this.layers.new_menu_open);
    this.project.set_value(String(id));
    this.cx.notify();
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
      .label(name)
      .selected(picked)
      .disabled(word === "Missing")
      .on_click((_, cx) => {
        this.harness = id;
        cx.notify();
      })
      .child(Icon.new(icon).ink(picked ? "accent" : "secondary"))
      .child(Text.new(name).flex_1())
      .child(StatusPill.new(tone, word));
  }

  newSession() {
    const harness = this.picked();
    const [, name] = HARNESSES.find(([id]) => id === harness);
    const request = this.request();
    const why = !this.project.value() ? "Add a folder first: a session works in a project." : isTab(harness) ? "It opens in a session of the project, and none is open. Start one with an agent first." : `${name} is not installed.`;
    const add = Row.new()
      .spacing("sm")
      .child(Input.new(this.folder).label("Folder to add").flex_1().min_w_0())
      .child(
        browseButton("new-browse", (path) => {
          if (!this.layers.new_menu_open.is_open()) return;
          this.folder.set_value(path);
          void this.addFolder();
        }),
      )
      .child(Button.new("new-add").label("Add folder").icon("plus").disabled(this.folder.value().trim() === "").on_click(() => void this.addFolder()));
    return FormModal.new(this.layers.new_menu_open, "New session")
      .description("An agent, a shell or a browser in one of your projects.")
      .width(560)
      .submit_label(isTab(harness) ? `Open ${name}` : `Start ${name}`)
      .submit_disabled(!request)
      .submitting(this.sending)
      .on_submit(() => void this.start())
      .on_close((_, cx) => {
        for (const state of [this.folder, this.title, this.prompt, this.address]) state.set_value("");
        this.harness = "";
        this.closed("new_menu_open");
        cx.notify();
      })
      .child(field("Project", Select.new(this.project).label("Project").placeholder("No project yet").on_change((_, cx) => cx.notify()), add))
      .child(field("Start with", Stack.new().spacing("xxs").children(HARNESSES.map((one) => this.harnessRow(one)))))
      .when(!request, (form) => form.child(hint(why, "warning")))
      .when(harness === "browser", (form) => form.child(field("Address", Input.new(this.address).label("Address"), hint("Empty: a blank tab."))))
      .when(canTell(harness), (form) => form.child(field("Title", Input.new(this.title).label("Title"))).child(field("Prompt", TextArea.new(this.prompt).label("Prompt").height(72), hint("Sent when the agent is ready. Optional."))));
  }

  // ---- the first run, and the setup checklist ----

  send(request) {
    return send(request);
  }

  /** Has the core look for the agents again: it does for a focus on its setup, which closing this gives back. */
  checkAgain() {
    send({ type: "rescan" });
    send({ type: "set_focus", widget: "setup" });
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
    else this.layers.welcome.commit();
  }

  async addFirst(path) {
    if (await this.add(path)) this.layers.welcome.commit();
  }

  /** Opens a folder without making it a project. */
  async look(path) {
    if ((await send({ type: "open_workspace", path })).ok) this.layers.welcome.commit();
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
      .on_close((_, cx) => {
        this.welcomeFolder.set_value("");
        this.mainFolder.set_value("");
        this.closed("welcome");
        cx.notify();
      })
      .footer_action(
        Row.new()
          .spacing("sm")
          .child(
            Button.new("welcome-gallery").label("Explore Kit Gallery").variant("ghost").on_click(() => {
              setUi(OPENS.kit_gallery);
              this.layers.welcome.close();
            }),
          )
          .child(Button.new("welcome-dismiss").label("Dismiss").variant("ghost").on_click(() => this.layers.welcome.close())),
      )
      .child(
        Row.new()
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
    // each is nothing at all while it is closed, and so is what holds them
    return Stack.new()
      .absolute()
      .child(this.newSession())
      .child(this.welcome())
      .child(this.finder())
      .child(CommandPalette.new(palette_open).on_run((id) => void this.choose("palette_open", id)))
      .child(CommandPalette.new(quick_open).on_run((id) => void this.choose("quick_open", id)))
      .child(CommandPalette.new(folder_open).on_run((id, cx) => this.chooseToBrowse(id, cx)));
  }
}
