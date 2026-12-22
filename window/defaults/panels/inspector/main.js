// The inspector, right of the work: the session on screen and what its agents ask and run, messages
// between live agent tabs, the bell's feed, and the mods' panes. `ui.inspector_tab` is the tab shown.
// Each tab is a file here; this one has what they share: what is watched, what is folded and open,
// and the one field that is written in at a time.

import { View } from "gpui-kit";
import { Button, IconButton, Input, InputState, Panel, Row, ScrollArea, Section, Tabs, Text } from "deckhand-ui";
import { command, run, setUi, toast, watch } from "deckhand";
import { shallow } from "../../lib/store.js";
import { TABS, agentsOf, noticesOf, on, peersOf, sessionOf, tabOf } from "./model.js";
import { modsTab } from "./mods.js";
import { notificationsTab } from "./notifications.js";
import { peersTab } from "./peers.js";
import { sessionTab } from "./session.js";

const DRAWN = { session: sessionTab, peers: peersTab, notifications: notificationsTab, mods: modsTab };

export default class Inspector extends View {
  init() {
    this.tab = watch(tabOf);
    this.unread = watch((s) => s.notifications.unread ?? 0);
    this.held = watch((s) => noticesOf(peersOf(s)).length);

    this.session = watch(on("session", sessionOf), shallow);
    this.agents = watch(on("session", agentsOf), shallow);
    this.needing = watch(on("session", (s) => s.attention?.waiting));
    this.ide = watch(on("session", (s) => s.ui.ide_open === true));

    this.peers = watch(on("peers", peersOf), shallow);
    this.peerAgents = watch(on("peers", (s) => s.agents?.items));
    this.titles = watch(on("peers", (s) => Object.fromEntries((s.sessions.open ?? []).map((one) => [one.id, one.title]))), shallow);
    this.inbox = watch(on("peers", (s) => s.atlas.inbox?.items));

    this.notices = watch(on("notifications", (s) => s.notifications.items));
    this.web = watch(on("notifications", (s) => s.notifications.web));
    this.current = watch(on("notifications", (s) => s.desk.current_session));

    this.mods = watch(on("mods", (s) => s.mods.items));

    /** Sections that are closed, rows that are open, lists shown whole: by their key. */
    this.toggled = new Set();
    /** Chosen options of the questions that take more than one. @type {Map<string, Set<number>>} */
    this.chosen = new Map();
    this.field = InputState.new("Write, then press Enter");
    this.field.on("submit", (_, cx) => this.submit(cx));
    /** What the field is for: its key, and the command of what is written. @type {{ key: string; make: (text: string) => import("deckhand").Command } | null} */
    this.writing = null;
    this.drafts = new Map();
    this.sending = false;
  }

  // ---- what the tabs share ----

  /** Sends a command and says why it was refused. One to confirm first is asked about by the window. */
  async send(/** @type {import("deckhand").Command} */ request) {
    const result = await command(request);
    if (!result.ok && !result.needs_confirmation) toast(result.error || "Deckhand could not do that", "danger");
    return result;
  }

  has(key) {
    return this.toggled.has(key);
  }

  toggle(cx, key) {
    if (!this.toggled.delete(key)) this.toggled.add(key);
    cx.notify();
  }

  /** A titled group that folds. */
  group(key, title, count, children) {
    const closed = this.has(`closed:${key}`);
    const chevron = IconButton.new(`fold-${key}`, closed ? "chevron-right" : "chevron-down", closed ? `Show ${title}` : `Hide ${title}`);
    const section = Section.new(title).action(chevron.size("sm").on_click((_, cx) => this.toggle(cx, `closed:${key}`)));
    if (count !== null) section.count(count);
    return closed ? section : section.children(children);
  }

  /** The button that opens the field for `key`, or the field itself. `make` is the command of its text. */
  composer(key, label, make) {
    if (this.writing?.key !== key) {
      return Button.new(`write-${key}`).label(label).icon("pencil").size("sm").disabled(this.sending).on_click((_, cx) => this.write(cx, key, make));
    }
    return Row.new()
      .w_full()
      .spacing("xs")
      .child(Input.new(this.field).label(label).disabled(this.sending).flex_1().min_w_0())
      .child(Button.new(`send-${key}`).label("Send").variant("primary").loading(this.sending).on_click((_, cx) => this.submit(cx)))
      .child(IconButton.new(`cancel-${key}`, "close", "Close").disabled(this.sending).on_click((_, cx) => this.write(cx)));
  }

  /** Moves the field, or puts it away. What was written elsewhere is there again on the way back. */
  write(cx, key = "", make = null) {
    if (this.writing) this.drafts.set(this.writing.key, this.field.value());
    this.writing = key ? { key, make } : null;
    this.field.set_value(this.drafts.get(key) ?? "");
    if (key) this.field.focus();
    cx.notify();
  }

  submit(cx) {
    const text = this.field.value().trim();
    const writing = this.writing;
    if (!writing || this.sending || text === "") return;
    this.sending = true;
    cx.notify();
    cx.spawn(async (cx) => {
      const { ok, data } = await this.send(writing.make(text));
      this.sending = false;
      if (ok) {
        this.field.set_value("");
        this.write(cx);
        toast(data?.waits ? `It is sent later: ${data.waits}` : "Sent", "success");
      }
      cx.notify();
    });
  }

  // ---- the panel ----

  header() {
    const counts = { peers: this.held.value, notifications: this.unread.value };
    const labels = TABS.map(([id, label]) => (counts[id] > 0 ? `${label} ${counts[id]}` : label));
    return [
      Row.new()
        .flex_none()
        .spacing("sm")
        .inset("md", "sm")
        .child(Text.new("Inspector").weight("semibold").flex_1())
        .child(IconButton.new("inspector-close", "close", "Close the inspector").on_click(() => run("toggle_right"))),
      Tabs.new("inspector-tabs", labels).index(TABS.findIndex(([id]) => id === this.tab.value)).on_select((index) => setUi({ inspector_tab: TABS[index][0] })).flex_none().px(12),
    ];
  }

  render() {
    const tab = this.tab.value;
    return Panel.new().children(this.header()).child(ScrollArea.new(`inspector-${tab}`).child(DRAWN[tab](this)));
  }
}
