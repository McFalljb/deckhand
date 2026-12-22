// The inspector, right of the work: what is in front and what it asks and runs, messages between live
// agent tabs, the bell's feed, and the mods' panes. `ui.inspector_tab` is the tab shown.
// Each tab is a file here; this one has what they share: what is watched, what is folded and open,
// and the one field that is written in at a time.

import { View } from "gpui-kit";
import { Button, Divider, Icon, IconButton, Input, InputState, OverlayState, Panel, Row, ScrollArea, Section, Stack, StatusPill, Tabs, Text } from "deckhand-ui";
import { command, run, setUi, store, toast, watch } from "deckhand";
import { shallow } from "../../lib/store.js";
import { Answer } from "./answer.js";
import { detail } from "./detail.js";
import { TABS, agentsOf, docOf, headOf, noticesOf, on, outlineOf, peersOf, sessionOf, tabOf, toolsOf, unseenOf } from "./model.js";
import { modsTab } from "./mods.js";
import { notificationsTab } from "./notifications.js";
import { peersTab } from "./peers.js";
import { sessionTab } from "./session.js";

const DRAWN = { session: sessionTab, peers: peersTab, notifications: notificationsTab, mods: modsTab };

export default class Inspector extends View {
  init() {
    this.tab = watch(tabOf);
    this.head = watch(headOf, shallow);
    this.unread = watch((s) => s.notifications.unread ?? 0);
    this.held = watch((s) => noticesOf(peersOf(s)).length);

    this.session = watch(on("session", sessionOf), shallow);
    this.agents = watch(on("session", agentsOf), shallow);
    this.doc = watch(on("session", docOf), shallow);
    this.outline = watch(on("session", outlineOf));
    this.tools = watch(on("session", toolsOf), shallow);
    /** Whether what an agent's rows offer may be done from here, and its questions answered. */
    this.mayAct = watch((s) => s.desk.allowed?.["panel.action"] === true);
    this.mayAnswer = watch((s) => s.desk.allowed?.action_item_answer !== false);
    this.unseen = watch(on("session", unseenOf), shallow);
    /** The answers the agents have yet to receive: `tab:item:rev` to its `selected` and `text`. */
    this.queued = watch(on("session", (s) => s.queued_answers));
    this.ide = watch(on("session", (s) => s.ui.ide_open === true));

    this.peers = watch(on("peers", peersOf), shallow);
    this.peerAgents = watch(on("peers", (s) => s.agents?.items));
    this.titles = watch(on("peers", (s) => Object.fromEntries((s.sessions.open ?? []).map((one) => [one.id, one.title]))), shallow);
    this.inbox = watch(on("peers", (s) => s.atlas.inbox?.items));

    this.notices = watch(on("notifications", (s) => s.notifications.items));
    this.web = watch(on("notifications", (s) => s.notifications.web));
    this.current = watch(on("notifications", (s) => s.desk.current_session));

    this.mods = watch((s) => (["session", "mods"].includes(tabOf(s)) ? s.mods.items : null));

    /** Sections that are closed, rows that are open, lists shown whole: by their key. */
    this.toggled = new Set();
    /** Options chosen and not sent yet, by the key of their question's field. @type {Map<string, Set<number>>} */
    this.chosen = new Map();
    this.field = InputState.new("Write, then press Enter");
    this.field.on("submit", (_, cx) => this.submit(cx));
    /**
     * What the field is for: its key, the command of what is written, the text it began with, and
     * whether it is sent without any.
     * @type {{ key: string; make: (text: string) => import("deckhand").Command; from: string; blank: () => boolean } | null}
     */
    this.writing = null;
    this.drafts = new Map();
    this.sending = false;
    this.answer = new Answer(this);
    this.details = OverlayState.new("modal");
    /** The worker or the shell whose details are open, by its key. */
    this.inspected = "";

    store.subscribeWithSelector((s) => s.navigation.focus_widget, (widget) => this.asked(widget));
    this.asked(store.getState().navigation.focus_widget);
  }

  /**
   * View > Notifications, its shortcut and the palette put the core's focus on `notifications`. That is
   * asked once: the focus is given back, so that the next time is a change again.
   */
  asked(widget) {
    if (widget !== "notifications") return;
    setUi({ inspector_tab: "notifications" });
    if (store.getState().desk.right_open !== true) this.send({ type: "set_layout", right_open: true });
    this.send({ type: "set_focus", widget: "" });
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

  /** Opens the details of a worker or a shell. */
  inspect(cx, key) {
    this.inspected = key;
    this.details.open();
    cx.notify();
  }

  /** A titled group that folds. `count` is a number, or words that say more. */
  group(key, title, count, children) {
    const closed = this.has(`closed:${key}`);
    const chevron = IconButton.new(`fold-${key}`, closed ? "chevron-right" : "chevron-down", closed ? `Show ${title}` : `Hide ${title}`);
    const section = Section.new(title);
    if (typeof count === "number") section.count(count);
    else if (count) section.action(Text.new(count).size("sm").ink("muted"));
    section.action(chevron.variant("ghost").size("sm").on_click((_, cx) => this.toggle(cx, `closed:${key}`)));
    return closed ? section : section.children(children);
  }

  /**
   * The button that opens the field for `key`, or the field itself. `make` is the command of its text,
   * `from` the text it has at first, and `blank` says whether it can be sent without any.
   */
  composer(key, label, make, from = "", blank = () => false) {
    if (this.writing?.key !== key) {
      return Button.new(`write-${key}`).label(label).icon("pencil").size("sm").disabled(this.sending).on_click((_, cx) => this.write(cx, { key, make, from, blank }));
    }
    return Row.new()
      .w_full()
      .spacing("xs")
      .child(Input.new(this.field).label(label).disabled(this.sending).flex_1().min_w_0())
      .child(Button.new(`send-${key}`).label("Send").variant("primary").loading(this.sending).on_click((_, cx) => this.submit(cx)))
      .child(IconButton.new(`cancel-${key}`, "close", "Close").disabled(this.sending).on_click((_, cx) => this.write(cx)));
  }

  /** Moves the field, or puts it away. What was written elsewhere is there again on the way back. */
  write(cx, next = null) {
    const { writing, drafts } = this;
    if (writing && this.field.value() !== writing.from) drafts.set(writing.key, this.field.value());
    else if (writing) drafts.delete(writing.key);
    this.writing = next;
    this.field.set_value(next ? (drafts.get(next.key) ?? next.from) : "");
    if (next) this.field.focus();
    cx.notify();
  }

  submit(cx) {
    const text = this.field.value().trim();
    const writing = this.writing;
    if (writing && (text !== "" || writing.blank())) this.deliver(cx, writing.key, writing.make(text));
  }

  /** Sends what was chosen or written for `key`. Once it is taken, what was drafted of it is done with. */
  deliver(cx, key, request) {
    if (this.sending) return;
    this.sending = true;
    cx.notify();
    cx.spawn(async (cx) => {
      const { ok, data } = await this.send(request);
      this.sending = false;
      if (ok) {
        this.chosen.delete(key);
        if (this.writing?.key === key) {
          this.drafts.delete(key);
          this.writing = null;
          this.field.set_value("");
        }
        this.answer.sent(key);
        toast(data?.waits ? `It is sent later: ${data.waits}` : "Sent", "success");
      }
      cx.notify();
    });
  }

  // ---- the panel ----

  /** What is in front, whatever tab of the inspector is shown. It stays while what is under it scrolls. */
  header() {
    const { icon, title, tone, status, others } = this.head.value;
    const counts = { peers: this.held.value, notifications: this.unread.value };
    const labels = TABS.map(([id, label]) => (counts[id] > 0 ? `${label} ${counts[id]}` : label));
    return Stack.new()
      .flex_none()
      .child(
        Row.new()
          .h(44)
          .spacing("sm")
          .inset("md", "none")
          .child(Icon.new(icon))
          .child(Text.new(title).weight("semibold").flex_1().min_w_0())
          .when(status !== "", (el) => el.child(StatusPill.new(/** @type {any} */ (tone), status)))
          .child(IconButton.new("inspector-close", "panel-right", "Hide the inspector").variant("ghost").on_click(() => run("toggle_right"))),
      )
      .when(others > 0, (el) => el.child(Row.new().inset("md", "none").pb(8).child(Button.new("needs-you").label(`Needs you (${others}) →`).tooltip("The next session that waits for you").variant("subtle").w_full().on_click(() => run("next_needing_you")))))
      .child(Tabs.new("inspector-tabs", labels).index(TABS.findIndex(([id]) => id === this.tab.value)).on_select((index) => setUi({ inspector_tab: TABS[index][0] })).flex_none().px(12))
      .child(Divider.new());
  }

  render(cx) {
    const tab = this.tab.value;
    return Panel.new()
      .child(this.header())
      .child(ScrollArea.new(`inspector-${tab}`).child(DRAWN[tab](this, cx)))
      .child(detail(this, cx))
      .child(this.answer.render());
  }
}
