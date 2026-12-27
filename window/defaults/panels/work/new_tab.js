// What the + of a strip opens in the session: a shell, a page or a file. An agent is not among them: it starts
// from its project or from Chats. And the two forms some of it needs first: an app, by its name in the project
// or by a command, and a file, by its path.

import { command } from "deckhand";
import { FormModal, Input, InputState, OverlayState, Row, ScrollArea, Stack, Text } from "deckhand-ui";
import { went } from "../settings/model.js";
import { may, send } from "./send.js";

/** @import { AppChoice, AppRow, SessionId } from "../../lib/protocol.gen.js" */
/** @import { PanelCommand } from "../../lib/store.js" */
/** @import { Pane, Session } from "./model.js" */

const TITLES = { editor: "Open in an editor", markdown: "Open as Markdown" };
/** What opens a file as each of them. */
const OPENS = /** @type {const} */ ({ editor: "file.open", markdown: "doc.open_markdown" });

export class NewTab {
  /** In the view's `init`. */
  constructor() {
    this.appForm = OverlayState.new("modal");
    this.app = InputState.new("Filter the apps, or type a command");
    this.app.on("change", (_, cx) => cx.notify());
    /** The session an app or a file opens in: that of the strip, whatever comes on screen meanwhile. @type {SessionId | undefined} */
    this.session = undefined;
    /** @type {AppRow[]} */
    this.apps = [];
    this.reading = false;
    /** Which opening of the form this is: what an earlier one asked for is not for it. */
    this.gen = 0;

    this.fileForm = OverlayState.new("modal");
    this.path = InputState.new("docs/README.md");
    this.path.on("change", (_, cx) => cx.notify());
    /** @type {"editor" | "markdown"} */
    this.kind = "editor";
    /** Which opening of that form this is. */
    this.fileGen = 0;

    /** How many files changed in the folder of a session, as the core counted them last. @type {{ session?: SessionId, files: number }} */
    this.changes = { files: 0 };
    this.counts = 0; // which of the counts is the last
  }

  /** Has the changes of a session counted anew, for the menu that is open: `then` runs once the number is there. @param {Session} session @param {() => void} then */
  async count({ id, folder, remote }, then) {
    if (remote || !folder || !may("changes.list")) return;
    const turn = ++this.counts;
    const ended = await command({ type: "changes.list", path: folder });
    if (turn !== this.counts || ended.end !== "ok" || ended.reply.loading) return;
    this.changes = { session: id, files: new Set(ended.reply.files.filter(({ scope }) => scope === "uncommitted").map(({ file }) => file.path)).size };
    then();
  }

  /**
   * The menu's items for `pane`. The panes for files take those alone; the core puts everything else among the session's own.
   * @param {{ session: Session, pane: Pane | undefined, focused: boolean, files: boolean, chat: boolean }} at
   * @returns {import("./menu.js").Item[]}
   */
  items({ session: { id, home, remote }, pane, focused, files, chat }) {
    const own = !remote && !home;
    /** Those that take no pane open in the one that has the keyboard. @param {PanelCommand} request */
    const open = (request) => () => void this.inPane(pane, focused, request);
    const changed = this.changes.session === id ? this.changes.files : 0;
    const documents = [
      { id: "changes", label: "Changes", section: "Files", disabled: !own || chat || !may("changes.open"), detail: changed > 0 ? `${changed} changed` : "", on: open({ type: "changes.open", session: id }) },
      { id: "editor", label: "Editor…", section: "Files", disabled: Boolean(remote) || !may(OPENS.editor), on: (cx) => this.askFile(cx, id, "editor") },
      { id: "markdown", label: "Markdown…", section: "Files", disabled: Boolean(remote) || !may(OPENS.markdown), on: (cx) => this.askFile(cx, id, "markdown") },
    ];
    if (files) return documents;
    return [
      { id: "shell", label: "Shell", section: "Terminal", disabled: !may("shell.open"), on: () => void send({ type: "shell.open", session: id, ...(pane?.id && !remote && { pane: pane.id }) }) },
      { id: "browser", label: "Browser", section: "Pages", disabled: !own || !may("browser.open"), on: open({ type: "browser.open", session: id, url: "about:blank" }) },
      { id: "app", label: "App…", section: "Pages", disabled: !own || !may("app.open"), on: (cx) => this.askApp(cx, id) },
      ...documents,
    ];
  }

  async inPane(pane, focused, request) {
    if (pane?.id && !focused && !went(await send({ type: "pane.focus", pane: pane.id }))) return;
    await send(request);
  }

  // ---- an app ----

  /** The apps of `.deckhand/apps.json` come while the form is open: a command needs none. @param {SessionId} session */
  askApp(cx, session) {
    const gen = ++this.gen;
    Object.assign(this, { session, apps: [], reading: true });
    this.app.set_value("");
    this.appForm.open();
    this.app.focus();
    cx.notify();
    cx.spawn(async (cx) => {
      const ended = await send({ type: "app.list", session }, () => gen === this.gen);
      if (gen !== this.gen) return;
      this.reading = false;
      // the core opens an app by its name: another of the same is out of reach
      if (ended.end === "ok") this.apps = ended.reply.apps.filter(({ name }, i, all) => all.findIndex((one) => one.name === name) === i);
      cx.notify();
    });
  }

  /** @param {AppChoice} app */
  async openApp(app) {
    const { gen } = this;
    const wanted = () => gen === this.gen;
    if (went(await send({ type: "app.open", session: this.session, app }, wanted)) && wanted()) this.appForm.commit();
  }

  appDialog() {
    const text = this.app.value().trim();
    const found = this.apps.filter(({ name }) => name.toLowerCase().includes(text.toLowerCase()));
    const [first] = found;
    const off = !may("app.open");
    const none = this.reading ? "Reading the project's apps…" : this.apps.length === 0 ? "This project declares no apps in .deckhand/apps.json. A command opens one all the same." : "No app of the project has this name.";
    const listed = (/** @type {string} */ name) => void this.openApp({ kind: "listed", name });
    // (typed as in a shell, so a shell reads it)
    const typed = () => void this.openApp({ kind: "one_off", argv: ["/bin/sh", "-c", text] });
    const row = (label, detail, on) =>
      Row.new()
        .label(`${label}, ${detail}`)
        .spacing("sm")
        .inset("sm", "xs")
        .disabled(off)
        .on_click(on)
        .child(Text.new(label).weight("medium").flex_none())
        .child(Text.new(detail).size("sm").ink("muted").mono().flex_1().min_w_0());
    return FormModal.new(this.appForm, "New app tab")
      .width(520)
      .submit_label(first ? `Open ${first.name}` : "Run command")
      .submit_disabled(off || (!first && text === ""))
      .on_submit(() => (first ? listed(first.name) : typed()))
      .on_close(() => void this.gen++)
      .child(Input.new(this.app).label("App or command"))
      .child(found.length > 0 ? ScrollArea.new("apps").max_h(280).child(Stack.new().children(found.map(({ name, argv, folder }) => row(name, folder ? `${argv.join(" ")} · ${folder}` : argv.join(" "), () => listed(name))))) : Text.new(none).size("sm").ink("muted").wrap())
      // Enter opens the app: to run the words instead is said
      .when(first !== undefined && text !== "", (modal) => modal.child(row("Run as a command", text, typed)));
  }

  // ---- a file ----

  /** @param {SessionId} session @param {"editor" | "markdown"} kind */
  askFile(cx, session, kind) {
    this.fileGen++;
    Object.assign(this, { session, kind });
    this.path.set_value("");
    this.fileForm.open();
    this.path.focus();
    cx.notify();
  }

  async openFile(path) {
    const { fileGen: gen } = this;
    const wanted = () => gen === this.fileGen;
    if (went(await send({ type: OPENS[this.kind], session: this.session, path }, wanted)) && wanted() && this.path.value().trim() === path) this.fileForm.commit();
  }

  fileDialog() {
    const path = this.path.value().trim();
    return FormModal.new(this.fileForm, TITLES[this.kind])
      .submit_label("Open")
      .submit_disabled(path === "" || !may(OPENS[this.kind]))
      .on_submit(() => void this.openFile(path))
      .on_close(() => void this.fileGen++)
      .child(Input.new(this.path).label("Path"))
      .child(Text.new("From the session's folder, or a whole path.").size("sm").ink("muted").wrap());
  }
}
