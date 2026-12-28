// Services: the programs Deckhand keeps running on this Mac, their logs, and the text that defines them.
// A page over the work area, while the core has it in the left column or gives it the focus.

import { View, div } from "gpui-kit";
import { Badge, Card, CodeEditor, CodeEditorState, ConfirmModal, Divider, EmptyState, FormModal, IconButton, InputState, ListDetailShell, OverlayState, Row, ScrollArea, SearchInput, Stack, StatusPill, Text } from "deckhand-ui";
import { store, toast, watch } from "deckhand";
import { ask, unlisted } from "../atlas/ask.js";
import { pageWithTitle, watchTitle } from "../sidebar/title.js";
import { entry, facts, line, matches, note, plural, press } from "../atlas/words.js";

/** Each status: its tone, its word and its place in the list, the ones to look at first. @type {Record<string, [import("../atlas/words.js").Tone, string, number]>} */
const STATUS = {
  failed: ["danger", "Failed", 1],
  away: ["warning", "Away", 2],
  unhealthy: ["danger", "Unhealthy", 3],
  waiting: ["warning", "Waiting", 4],
  backoff: ["warning", "Starts again soon", 4],
  starting: ["accent", "Starting", 5],
  running: ["success", "Running", 5],
  stopping: ["accent", "Stopping", 5],
  stopped: ["neutral", "Stopped", 6],
};
const HEALTH = { ok: "Healthy", failing: "Its health check fails", unknown: "Checking its health" };
const FOLLOW_MS = 1000;
/** As many lines of a log as are drawn. */
const LINES = 400;

/** What a new one starts from: all but its name is a comment, so nothing runs that the user did not write. */
export const TEMPLATE = `# A program Deckhand keeps running on this Mac.
name = ""
# description = "What it serves"
# argv = ["npm", "run", "dev"]    # the program and its arguments, or:
# cmd = "npm run dev"             # a command line, run by your login shell
# cwd = "~/src/app"               # where it runs (default: your home folder)
# ports = [5173]                  # the ports it listens on (1024-65535)
# health = "tcp:5173"             # healthy while something answers there
# open = "http://127.0.0.1:5173/" # what Open shows (one of its ports)
# restart = "on-failure"          # on-failure, always or never
# start = "deckhand"              # deckhand (when Deckhand starts) or manual
`;

const statusOf = (one) => STATUS[one.status] ?? STATUS.stopped;
const nameOf = (one) => one.name || one.id;

/** What can be done with one now, and why it cannot be started. */
export function offers({ status, open, changed }, { keep_sessions: keep = true, may_run: may = true }) {
  return {
    start: may && ["stopped", "failed", "backoff"].includes(status),
    stop: may && ["waiting", "backoff", "starting", "running", "unhealthy"].includes(status),
    restart: may && ["starting", "running", "unhealthy"].includes(status),
    open: status === "running" && !!open,
    why: !keep ? "Services need Keep sessions running." : changed ? "Its text changed: review it first." : "",
  };
}

/** The ones to look at first, by name in each; those of `order` stay where they were. */
export function ordered(items, order = []) {
  const place = (one) => (order.includes(one.id) ? order.indexOf(one.id) : order.length);
  return [...items].sort((a, b) => place(a) - place(b) || statusOf(a)[2] - statusOf(b)[2] || nameOf(a).toLowerCase().localeCompare(nameOf(b).toLowerCase()) || (a.id < b.id ? -1 : 1));
}

/** Whether the core asks for it, and no other page was asked for since, which the core has not told of yet. */
export const isOpen = ({ navigation, ui }) => (navigation.left_tab === "services" || navigation.focus_widget === "services") && ![ui.jobs_open, ui.mods_open, ui.atlas_open].includes(true);

export default class Services extends View {
  init(_, cx) {
    this.titleHere = watchTitle();
    this.cx = cx;
    this.search = InputState.new("Search services");
    this.search.on("change", (_, cx) => cx.notify());
    this.order = []; // the rows as they were at the first press, by id
    this.areaWidth = Infinity;
    this.showDetail = false;
    this.chosen = "";
    this.log = null; // {id, text, part, error} of the one that is followed

    this.editor = OverlayState.new("modal");
    this.text = CodeEditorState.new("toml", "service.toml");
    this.text.on("change", (_, cx) => {
      this.editor.set_dirty(!!this.edited && this.text.value() !== this.edited.text);
      cx.notify();
    });
    this.edited = null; // {id, name, text, changed}; no id: a new one
    this.sending = false;
    this.refusal = "";
    this.turn = 0; // of the text that was asked for last: an answer to anything before it is of a draft that is gone
    this.confirm = OverlayState.new("modal");
    this.doomed = null;

    this.asked = watch(isOpen, (was, now) => {
      if (was && !now && !this.busy()) this.left();
      return was === now;
    });
    // while it is closed no change draws it
    this.state = watch((s) => (isOpen(s) || this.busy() ? s.services : null));
  }

  /** Something else is on screen. */
  left() {
    Object.assign(this, { log: null, order: [] });
    this.turn++; // a text that is not here yet does not open over another page
  }

  /** A form closed: what was asked for meanwhile can show. */
  settled(cx) {
    if (!this.asked.value) this.left();
    cx.notify();
  }

  /** From the first press on, a row does not move under the pointer. */
  hold() {
    if (this.order.length === 0) this.order = ordered(this.state.value.items).map((one) => one.id);
  }

  close() {
    const { left_tab: left, focus_widget: widget } = store.getState().navigation;
    if (widget === "services") ask(this.cx, { type: "set_focus", widget: "" });
    if (left === "services") ask(this.cx, { type: "set_left_tab", tab: "sessions", keep_layout: true });
  }

  // ---- what it does ----

  send(cx, type, id) {
    this.hold();
    ask(cx, unlisted({ type, id }));
  }

  /** Reads the end of a log again and again, until it is closed or the page is left. */
  follow(cx, id) {
    const log = { id, text: null, part: false, error: "" };
    this.chosen = id;
    this.showDetail = true;
    this.log = log;
    const read = (cx) => {
      if (this.log !== log) return;
      ask(
        cx,
        unlisted({ type: "service_logs", id }),
        ({ text = "", from = 0 }) => {
          Object.assign(log, { text, part: from > 0 });
          this.cx.timer.after(FOLLOW_MS, read);
        },
        (why) => void (log.error = why),
      );
    };
    read(cx);
    cx.notify();
  }

  /** The text that runs, or the new one of a file that changed: saving it is what approves it. */
  edit(cx, one) {
    const turn = ++this.turn;
    const begin = (text, changed = false) => {
      if (turn !== this.turn) return;
      Object.assign(this, { edited: { id: one?.id ?? "", name: one ? nameOf(one) : "", text, changed }, sending: false, refusal: "" });
      this.text.set_value(text);
      this.editor.set_dirty(false);
      this.editor.open();
    };
    if (!one) begin(TEMPLATE);
    else ask(cx, unlisted({ type: "service_list", id: one.id }), ({ spec = "", changed_spec: changed }) => begin(changed ?? spec, changed !== undefined));
    cx.notify();
  }

  save(cx) {
    if (this.sending) return;
    const { turn, edited } = this;
    const { id } = edited;
    const toml = this.text.value();
    Object.assign(this, { sending: true, refusal: "" });
    ask(
      cx,
      unlisted({ type: "service_save", toml, ...(id && { id }) }),
      (said) => {
        if (turn !== this.turn) return;
        this.sending = false;
        this.chosen = said.id ?? id;
        if (this.log && this.log.id !== this.chosen) this.log = null;
        this.showDetail = true;
        const more = this.text.value() !== toml;
        this.editor.set_dirty(more);
        // it was typed on meanwhile: what was saved is what the rest is a change of
        if (more) this.edited = { id: this.chosen, name: edited.name || this.chosen, text: toml, changed: false };
        else this.editor.commit();
        if (said.note) toast(`Saved. ${said.note}`, "warning");
      },
      (why) => void (turn === this.turn && Object.assign(this, { sending: false, refusal: why })),
    );
    cx.notify();
  }

  // ---- drawing ----

  get compact() {
    return this.areaWidth < 640;
  }

  render() {
    // a form that is open holds a draft: it is finished first
    if (!this.asked.value && !this.busy()) return div().hidden();
    const state = this.state.value ?? {};
    const all = state.items ?? [];
    const items = ordered(all, this.order).filter((one) => matches(this.search.value(), nameOf(one), one.description, one.ports?.join(" ")));
    const chosen = items.find((one) => one.id === this.chosen) ?? items[0];
    const full = all.length >= (state.max ?? 32);
    const add = (id) => press(id, "New service", (cx) => this.edit(cx)).icon("plus").variant("primary").disabled(state.may_save !== true || full).tooltip(full ? "There is no room for another one" : "Keep a program running");
    const page =
      all.length === 0
        ? EmptyState.new(this.state.value ? "No services" : "Loading services…")
            .icon("network")
            .when(!!this.state.value, (empty) => empty
              .description("Keep a program running on this Mac. Deckhand restarts it after a failure and saves its log.")
              .action(add("services-first")))
        : this.list(items, chosen, state);
    const keep = (_, cx) => cx.stop_propagation(); // what is under the page hears nothing of the mouse
    const content = Stack.new()
      .size_full()
      .spacing("none")
      .when(state.keep_sessions === false, (el) =>
        el.child(
          Row.new()
            .inset("lg", "sm")
            .justify("between")
            .child(line("Services need Keep sessions running: while it is off, none starts.", "warning").flex_1().min_w_0())
            .child(press("services-keep", "Turn on", (cx) => ask(cx, { type: "set_keep_sessions", on: true })).size("sm")),
        ),
      )
      .child(Stack.new().flex_1().min_h_0().child(page));
    return div()
      .id("services-area")
      .on_size_change(({ width }, cx) => {
        if (this.areaWidth === width) return;
        this.areaWidth = width;
        cx.notify();
      })
      .size_full()
      .on_mouse_down("left", keep)
      .on_mouse_down("right", keep)
      .on_scroll_wheel(keep)
      .child(
        pageWithTitle("services-page", "Services", this.titleHere.value, all.length ? Badge.new(String(all.length)) : null)
          .when(all.length > 0, (el) => el.action(add("services-new")))
          .action(IconButton.new("services-close", "close", "Close Services").on_click(() => this.close()))
          .child(content),
      )
      .children(this.overlays());
  }

  list(items, chosen, state) {
    if (this.compact && this.showDetail && chosen?.id === this.chosen) {
      return Stack.new().size_full().spacing("none")
        .child(Row.new().flex_none().inset("md", "xs").child(press("services-back", "Back to services", (cx) => {
          this.showDetail = false;
          this.log = null;
          cx.notify();
        }).icon("arrow-left").variant("ghost")))
        .child(Divider.new())
        .child(Stack.new().flex_1().min_h_0().child(this.detail(chosen, state)));
    }
    const rows = items.map((one) => this.row(one, one === chosen));
    const empty = "Clear the search to see all services.";
    if (this.compact) {
      return Stack.new().size_full().spacing("none")
        .child(Stack.new().flex_none().inset("md").child(SearchInput.new(this.search).label("Search services").clearable()))
        .child(Divider.new())
        .child(rows.length ? ScrollArea.new("services-list").child(Stack.new().inset("xs").spacing("xxs").children(rows)) : EmptyState.new("No services match").description(empty));
    }
    const shell = ListDetailShell.new("services-list", "", this.search)
      .list_width(320, 260, Math.min(480, this.areaWidth - 320))
      .empty_list("No services match", empty)
      .empty_detail("No service selected")
      .when(chosen, (el) => el.detail(this.detail(chosen, state)));
    for (const row of rows) shell.row(row);
    return shell;
  }

  row(one, selected) {
    const [tone, word] = statusOf(one);
    const choose = (cx) => {
      this.hold();
      this.chosen = one.id;
      this.showDetail = true;
      if (this.log && this.log.id !== one.id) this.log = null;
      cx.notify();
    };
    return entry(nameOf(one), selected, choose, Row.new().spacing("sm").child(StatusPill.new(tone, word)).when(one.ports?.length, (el) => el.child(Text.new(one.ports.map((port) => `:${port}`).join(" ")).size("sm").ink("muted").mono())), ...(one.changed ? [Badge.new("Review its change").tone("warning")] : []));
  }

  detail(one, state) {
    const { id } = one;
    const [tone, word] = statusOf(one);
    const can = offers(one, state);
    const bad = ["failed", "unhealthy"].includes(one.status);
    const exit = one.last_exit ?? {};
    const known = facts([
      ["Ports", one.ports?.map((port) => `:${port}`).join(" ")],
      ["Health", HEALTH[one.health]],
      ["Up since", one.since],
      ["Started again", one.restarts ? plural(one.restarts, "time") : ""],
      ["Last exit", exit.known ? (exit.signal > 0 ? `Signal ${exit.signal}` : `Code ${exit.code}`) : ""],
      ["Starts", one.start === "manual" ? "When you start it" : "With Deckhand"],
    ]);
    const start = (type, label, icon) => press(`service-${label.toLowerCase()}`, label, (cx) => this.send(cx, type, id)).icon(icon).disabled(!!can.why).tooltip(can.why || `${label} ${nameOf(one)}`);
    const following = this.log?.id === id;
    return ScrollArea.new(`service-${id}`).child(
      Stack.new()
        .inset("lg")
        .spacing("lg")
        .child(Row.new().spacing("sm").flex_wrap().child(Text.new(nameOf(one)).size("lg").weight("semibold").wrap()).child(StatusPill.new(tone, word)))
        .child(
          Row.new()
            .spacing("sm")
            .flex_wrap()
            .when(can.start, (el) => el.child(start("service_start", "Start", "play").variant("primary")))
            .when(can.restart, (el) => el.child(start("service_restart", "Restart", "rotate-cw")))
            .when(can.stop, (el) => el.child(press("service-stop", "Stop", (cx) => this.send(cx, "service_stop", id)).icon("square")))
            .when(can.open, (el) => el.child(press("service-open", "Open", (cx) => (this.close(), ask(cx, { type: "browser_open", url: one.open }))).icon("external-link")))
            .child(press("service-logs", following ? "Hide logs" : "View logs", (cx) => (following ? ((this.log = null), cx.notify()) : this.follow(cx, id))).icon("square-terminal"))
            .child(
              press("service-edit", one.changed ? "Review change…" : "Edit…", (cx) => this.edit(cx, one))
                .icon("pencil")
                .variant(one.changed ? "primary" : "secondary")
                .disabled(state.may_save !== true),
            )
            .child(
              press("service-delete", "Delete…", (cx) => {
                this.doomed = one;
                this.confirm.open();
                cx.notify();
              })
                .variant("ghost")
                .disabled(state.may_delete !== true),
            ),
        )
        .when(one.description, (el) => el.child(line(one.description)))
        .when(one.note, (el) => el.child(line(one.note, bad ? "danger" : "secondary")))
        .when(can.why && (can.start || can.restart), (el) => el.child(line(can.why, "warning")))
        .when(one.wildcard, (el) => el.child(line("Your network can reach it: it listens on every address.", "warning")))
        .when(following, (el) => el.child(this.tail()))
        .child(Card.new().children(known)),
    );
  }

  tail() {
    const { id, text, part, error } = this.log;
    const lines = (text ?? "").trimEnd().split("\n");
    const cut = part || lines.length > LINES;
    return Card.new()
      .child(
        Row.new()
          .justify("between")
          .child(Row.new().flex_1().min_w_0().flex_wrap().spacing("sm").child(Text.new("Log").weight("medium")).when(!error, (el) => el.child(note(cut ? "Following the latest lines" : "Following this log"))))
          .when(error, (el) => el.child(press("service-retry", "Retry", (cx) => this.follow(cx, id)).size("sm")))
          .child(IconButton.new("service-copy", "copy", "Copy the log").disabled(!text).on_click((_, cx) => (cx.write_to_clipboard(text), toast("Copied")))),
      )
      .child(Divider.new())
      .child(error ? line(error, "danger") : text === null ? note("Loading service log…") : text === "" ? note("No log output yet.") : Text.new(lines.slice(-LINES).join("\n")).size("sm").mono().wrap());
  }

  busy() {
    return this.editor.is_open() || this.confirm.is_open();
  }

  overlays() {
    const { id = "", name = "", changed = false } = this.edited ?? {};
    const doomed = this.doomed;
    return [
      FormModal.new(this.editor, id ? `Edit ${name}` : "New service")
        .description("Saving approves exactly this text: Deckhand runs it as it is written, and asks again after any change.")
        .width(680)
        .submit_label("Save")
        .submitting(this.sending)
        .submit_disabled(!this.text.value().trim())
        .on_submit((cx) => this.save(cx))
        .on_close((_, cx) => {
          this.turn++;
          Object.assign(this, { edited: null, sending: false });
          this.settled(cx);
        })
        .when(changed, (el) => el.child(line("The file changed outside Deckhand. Review the new text below. Only the previous text is approved until you save.", "warning")))
        .child(CodeEditor.new(this.text).label("service.toml").height(360))
        .when(this.refusal, (el) => el.footer_action(line(this.refusal, "danger").size("sm").flex_1().min_w_0())),
      ConfirmModal.new(this.confirm, `Delete ${doomed ? nameOf(doomed) : ""}?`, "It stops, and its text, its logs and its record are removed.")
        .confirm_label("Delete service")
        .cancel_label("Keep it")
        .danger()
        .on_confirm((cx) => {
          if (this.log?.id === doomed.id) this.log = null;
          this.send(cx, "service_delete", doomed.id);
        })
        .on_close((_, cx) => this.settled(cx)),
    ];
  }
}
