// What the + of a strip opens, and the two forms some of it needs first: an app, by its name in the
// project or by a command, and a file, by its path.

import { FormModal, Input, InputState, OverlayState, Row, ScrollArea, Stack, Text } from "deckhand-ui";
import { store } from "deckhand";
import { HARNESSES } from "./model.js";
import { send } from "./send.js";

const AGENTS = ["claude", "codex", "agy", "copilot"];
const TITLES = { editor: "Open in an editor", markdown: "Open as Markdown" };

export class NewTab {
  /** In the view's `init`. */
  constructor() {
    this.appForm = OverlayState.new("modal");
    this.app = InputState.new("Filter the apps, or type a command");
    this.app.on("change", (_, cx) => cx.notify());
    /** The session an app or a file opens in: that of the strip, whatever comes on screen meanwhile. */
    this.session = 0;
    /** @type {{ name: string, argv: string[] }[]} */
    this.apps = [];
    this.reading = false;
    /** Which opening of the form this is: what an earlier one asked for is not for it. */
    this.gen = 0;

    this.fileForm = OverlayState.new("modal");
    this.path = InputState.new("docs/README.md");
    this.path.on("change", (_, cx) => cx.notify());
    /** @type {"editor" | "markdown"} */
    this.kind = "editor";
  }

  /**
   * The menu's items for `pane`. The IDE's panes take files; the core puts everything else among the session's own.
   * @param {{ session: any, pane: any, focused: boolean, ide: boolean, changes: number, chat: boolean }} at
   * @returns {import("./menu.js").Item[]}
   */
  items({ session, pane, focused, ide, changes, chat }) {
    const here = !session.machine;
    const own = here && !session.home;
    const { settings, workspaces } = store.getState();
    // what is installed is the word of the machine the session is on; a core starts no Copilot for another machine
    const away = workspaces?.machines?.find((one) => one.no === session.machine)?.harnesses;
    const lacks = (harness) => (here ? settings?.harnesses?.find((one) => one.id === harness)?.installed : away?.[harness]) === false;
    /** Those that take no pane open in the one that has the focus. */
    const open = (request) => () => void this.inPane(pane, focused, request);
    const files = [
      { id: "changes", label: "Changes", section: "Files", disabled: !own || chat, detail: changes > 0 ? `${changes} changed` : "", on: open({ type: "changes_open", session: session.id }) },
      { id: "editor", label: "Editor…", section: "Files", disabled: !here, on: (cx) => this.askFile(cx, session.id, "editor") },
      { id: "markdown", label: "Markdown…", section: "Files", disabled: !here, on: (cx) => this.askFile(cx, session.id, "markdown") },
    ];
    if (ide) return files;
    return [
      { id: "shell", label: "Shell", section: "Shell and agents", on: () => void send({ type: "new_shell_tab", session: session.id, ...(pane.id && here && { pane: pane.id }) }) },
      ...AGENTS.filter((harness) => here || harness !== "copilot").map((harness) => {
        const missing = lacks(harness);
        // the core takes `harness` too; it is left out for Claude Code
        return { id: harness, label: HARNESSES[harness], section: "Shell and agents", disabled: missing, detail: missing ? "Not installed" : "", on: open({ type: "new_claude_tab", session: session.id, ...(harness !== "claude" && { harness }) }) };
      }),
      { id: "browser", label: "Browser", section: "Pages", disabled: !own, on: open({ type: "browser_open", session: session.id, url: "" }) },
      { id: "app", label: "App…", section: "Pages", disabled: !own, on: (cx) => this.askApp(cx, session.id) },
      ...files,
      ...(session.project && here ? [{ id: "pi", label: "New pi session", section: "Session", on: () => void send({ type: "new_chat", project_id: session.project }) }] : []),
    ];
  }

  async inPane(pane, focused, request) {
    if (pane.id && !focused && !(await send({ type: "focus_pane", pane: pane.id })).ok) return;
    await send(request);
  }

  // ---- an app ----

  /** The apps of `.deckhand/apps.json` come while the form is open: a command needs none. */
  askApp(cx, session) {
    const gen = ++this.gen;
    Object.assign(this, { session, apps: [], reading: true });
    this.app.set_value("");
    this.appForm.open();
    this.app.focus();
    cx.notify();
    cx.spawn(async (cx) => {
      const { ok, data } = await send({ type: "app_declared", session }, () => gen === this.gen);
      if (gen !== this.gen) return;
      this.reading = false;
      // the core opens an app by its name, the first that has it (`app_entry`, src/core/app_tab_core.odin): another is out of reach
      if (ok) this.apps = (data?.apps ?? []).filter(({ name }, i, all) => all.findIndex((one) => one.name === name) === i);
      cx.notify();
    });
  }

  async openApp(what) {
    const { gen } = this;
    const wanted = () => gen === this.gen;
    if ((await send({ type: "new_app_tab", session: this.session, ...what }, wanted)).ok && wanted()) this.appForm.commit();
  }

  appDialog() {
    const text = this.app.value().trim();
    const found = this.apps.filter(({ name }) => name.toLowerCase().includes(text.toLowerCase()));
    const [first] = found;
    const none = this.reading ? "Reading the project's apps…" : this.apps.length === 0 ? "This project declares no apps in .deckhand/apps.json. A command opens one all the same." : "No app of the project has this name.";
    const row = (label, detail, on) =>
      Row.new()
        .label(`${label}, ${detail}`)
        .spacing("sm")
        .inset("sm", "xs")
        .on_click(on)
        .child(Text.new(label).weight("medium").flex_none())
        .child(Text.new(detail).size("sm").ink("muted").mono().flex_1().min_w_0());
    return FormModal.new(this.appForm, "New app tab")
      .width(520)
      .submit_label(first ? `Open ${first.name}` : "Run command")
      .submit_disabled(!first && text === "")
      .on_submit(() => void this.openApp(first ? { name: first.name } : { command: text }))
      .on_close(() => void this.gen++)
      .child(Input.new(this.app).label("App or command"))
      .child(found.length > 0 ? ScrollArea.new("apps").max_h(280).child(Stack.new().children(found.map(({ name, argv }) => row(name, (argv ?? []).join(" "), () => void this.openApp({ name }))))) : Text.new(none).size("sm").ink("muted").wrap())
      // Enter opens the app: to run the words instead is said
      .when(first !== undefined && text !== "", (modal) => modal.child(row("Run as a command", text, () => void this.openApp({ command: text }))));
  }

  // ---- a file ----

  askFile(cx, session, kind) {
    Object.assign(this, { session, kind });
    this.path.set_value("");
    this.fileForm.open();
    this.path.focus();
    cx.notify();
  }

  async openFile(path) {
    const { ok } = await send(this.kind === "markdown" ? { type: "markdown_open", session: this.session, path } : { type: "open_file", session: this.session, path });
    if (ok && this.path.value().trim() === path) this.fileForm.commit();
  }

  fileDialog() {
    const path = this.path.value().trim();
    return FormModal.new(this.fileForm, TITLES[this.kind])
      .submit_label("Open")
      .submit_disabled(path === "")
      .on_submit(() => void this.openFile(path))
      .child(Input.new(this.path).label("Path"))
      .child(Text.new("From the session's folder, or a whole path.").size("sm").ink("muted").wrap());
  }
}
