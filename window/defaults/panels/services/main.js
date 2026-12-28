// Services: the programs Deckhand keeps running, on this Mac and on the machines it knows, their logs, and the text that
// defines them. A page over the work area, while the core has it in the left column or gives it the focus.

import { View, div } from "gpui-kit";
import { Badge, Card, CodeEditor, CodeEditorState, ConfirmModal, Divider, EmptyState, FormModal, IconButton, InputState, ListDetailShell, OverlayState, Row, ScrollArea, SearchInput, Stack, StatusPill, Text } from "deckhand-ui";
import { command, store, toast, watch } from "deckhand";
import { shallow } from "../../lib/store.js";
import { entry, facts, line, matches, note, plural, press } from "../atlas/words.js";
import { about, isOffline, machineIn, machineOf, may, online, send, shows, since } from "../modals/parts.js";
import { went, whyNot } from "../settings/model.js";
import { pageWithTitle, watchTitle } from "../sidebar/title.js";
import { follow } from "../sidebar/act.js";

/** @typedef {import("../../lib/store.js").DeckhandState} State */
/** @typedef {import("../../lib/store.js").PanelCommand} Request */
/** @typedef {import("../../lib/protocol.gen.js").ServiceRow} Service */
/** @typedef {import("../../lib/protocol.gen.js").StreamPlace} StreamPlace */
/** @typedef {import("gpui-kit").Context} Context */
/** What is read of a log, of one service on one machine, from when it was opened until it is left. `at`: how far. @typedef {{ id: string, text: string | null, at?: StreamPlace, part: boolean, gap: boolean, error: string }} Log */
/** What the form is of; no `id`: a new one. `hash`: of the approved text, if it was made from that. @typedef {{ id: string, name: string, text: string, changed: boolean, hash?: string }} Edited */

/** Each status: its tone, its word and its place in the list, the ones to look at first. @type {Record<import("../../lib/protocol.gen.js").ServiceStatus, [import("../atlas/words.js").Tone, string, number]>} */
const STATUS = {
  failed: ["danger", "Failed", 1],
  waiting_for_review: ["warning", "Waits for your review", 2],
  away: ["warning", "Away", 2],
  unhealthy: ["danger", "Unhealthy", 3],
  waiting: ["warning", "Waiting", 4],
  backoff: ["warning", "Starts again soon", 4],
  starting: ["accent", "Starting", 5],
  running: ["success", "Running", 5],
  stopping: ["accent", "Stopping", 5],
  stopped: ["neutral", "Stopped", 6],
};
const HEALTH = { none: "", ok: "Healthy", failing: "Its health check fails", unknown: "Checking its health" };
const STARTS = { login: "When you log in", deckhand: "With Deckhand", manual: "When you start it" };
const FOLLOW_MS = 1000;
/** As many lines of a log as are kept and drawn. */
const LINES = 400;
/** Stands in the log where some of it is gone. */
export const GAP = "⋯ some of the log is gone here ⋯\n";
/** The switches that can hold a service back, and what the button says that turns one on. */
const SWITCHES = { "plugin.set_enabled": "Turn on mods", "machine.set_enabled": "Turn on other machines" };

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

const statusOf = (/** @type {Service} */ one) => STATUS[one.status];
const nameOf = (/** @type {Service} */ one) => one.name || one.service;
const portsOf = (/** @type {Service} */ { ports = [] }) => ports.map((port) => `:${port}`).join(" ");
const shown = shows("services", "workspaces", "actions");
/** What the page draws of the state. `keep`: whether sessions, and so services, outlive Deckhand's core. */
const read = (/** @type {State} */ s) => ({ ...shown(s), keep: s.views.settings?.settings.find((one) => one.name === "keep_sessions")?.value });
/** @typedef {ReturnType<typeof read>} Read */

/**
 * What Open sends. An address on the machine a service runs on is one of this Mac only if it runs here: of another
 * machine Deckhand opens the port there. `null`: there is no such page.
 * @param {Pick<Service, "service" | "open">} one @returns {Request | null}
 */
export function pageOf({ service, open }) {
  const machine = machineOf(service);
  if (!open || !machine) return open ? { type: "browser.open", url: open } : null;
  const [, port = "80", path] = open.match(/^http:\/\/(?:127\.0\.0\.1|localhost|\[::1\])(?::(\d+))?(?=[/?#]|$)(.*)$/) ?? [undefined, ""];
  const n = Number(port);
  return port && n >= 1 && n <= 65535 ? { type: "machine.open_page", machine, port: n, ...(path && { path }) } : null;
}

/** What can be done with one now, and why it cannot be started. @param {Service} one @param {Read} v */
export function offers(one, v) {
  const { status, service, changed, plugin } = one;
  const here = online(v, service);
  const able = (/** @type {import("../../lib/store.js").PanelCommandName} */ type) => here && may(v, type);
  const page = pageOf(one);
  return {
    start: able("service.start") && ["stopped", "failed", "backoff"].includes(status),
    stop: able("service.stop") && ["waiting", "backoff", "starting", "running", "unhealthy"].includes(status),
    restart: able("service.restart") && ["starting", "running", "unhealthy"].includes(status),
    page: status === "running" && page && able(page.type) ? page : null,
    logs: able("service.logs"),
    edit: !plugin && able("service.list") && able("service.save"),
    remove: !plugin && !machineOf(service) && able("service.delete"),
    why: changed || status === "waiting_for_review" ? (plugin ? "Its mod changed: review that first." : "Its text changed: review it first.") : "",
  };
}

/** The ones to look at first, by name in each; those of `order` stay where they were. @param {readonly Service[]} items @param {string[]} order */
export function ordered(items, order = []) {
  const place = (/** @type {Service} */ one) => (order.includes(one.service) ? order.indexOf(one.service) : order.length);
  return items.toSorted((a, b) => place(a) - place(b) || statusOf(a)[2] - statusOf(b)[2] || nameOf(a).toLowerCase().localeCompare(nameOf(b).toLowerCase()) || (a.service < b.service ? -1 : 1));
}

/** Puts what was read after what there is. @param {Log} log @param {import("../../lib/protocol.gen.js").ServiceLogsReply} reply */
export function append(log, { text, from, next, after, gap }) {
  const lines = `${log.text ?? ""}${gap ? GAP : ""}${text}`.split("\n");
  const cut = lines.length > LINES + 1; // (the last one is what comes after the last line's end)
  Object.assign(log, { text: (cut ? lines.slice(-LINES - 1) : lines).join("\n"), at: after ?? next, gap: log.gap || gap, part: log.part || cut || (log.text === null && from.offset > 0) });
}

/** How it ended last. @param {Service} one */
function endOf({ exit, last_exit: end }) {
  if (exit) return "signal" in exit ? `Signal ${exit.signal}` : `Code ${exit.code}`;
  return end?.result === "failed" ? (end.message ?? "It failed") : end?.result === "lost" ? "Not known" : "";
}

/** Whether the core asks for it, and no other page was asked for since, which the core has not told of yet. @param {State} s */
export const isOpen = ({ views: { desk, navigation }, ui }) => (desk?.left_tab === "services" || navigation?.focus === "services") && ![ui.jobs_open, ui.plugins_open, ui.atlas_open].includes(true);

export default class Services extends View {
  init(_, cx) {
    this.titleHere = watchTitle();
    this.cx = cx; // good across an `await`, which a handler's is not
    this.search = InputState.new("Search services");
    this.search.on("change", (_, cx) => cx.notify());
    /** The rows as they were at the first press. @type {string[]} */
    this.order = [];
    this.areaWidth = Infinity;
    /** The one that is followed. @type {Log | null} */
    this.log = null;
    /** Those with a command under way. @type {Set<string>} */
    this.busy = new Set();
    /** What the core refused, and the switches that would allow it. @type {{ id: string, why: string, switches: (keyof typeof SWITCHES)[] } | null} */
    this.refused = null;
    this.visit = 0; // goes up when the page is left: what was asked before is of another visit
    this.problem = ""; // why the services can't be read

    this.editor = OverlayState.new("modal");
    this.text = CodeEditorState.new("toml", "service.toml");
    this.text.on("change", (_, cx) => {
      this.editor.set_dirty(!!this.edited && this.text.value() !== this.edited.text);
      cx.notify();
    });
    /** @type {Edited | null} */
    this.edited = null;
    this.sending = false;
    this.refusal = "";
    this.turn = 0; // of the text that was asked for last: an answer to anything before it is of a draft that is gone
    this.confirm = OverlayState.new("modal");
    /** @type {Service | null} */
    this.doomed = null;

    this.asked = follow(isOpen, (open) => void (!open && !this.isForm() && this.left()));
    // while it is closed no change draws it
    this.state = watch((s) => (isOpen(s) || this.isForm() ? read(s) : null), shallow);
    // the core's own word for which one is shown
    this.chosen = follow((s) => (isOpen(s) && s.views.navigation?.page === "services" ? s.views.navigation.service : undefined), (id) => {
      if (id) {
        this.chosen = id;
        this.showDetail = true;
      }
    }).value ?? "";
    this.showDetail = !!this.chosen;
    this.stale = follow((s) => isOpen(s) && !isOffline(s), (now) => void (this.stale = now)).value;
  }

  /** Something else is on screen. */
  left() {
    Object.assign(this, { log: null, order: [], refused: null, problem: "" });
    this.visit++;
    this.turn++; // a text that is not here yet does not open over another page
  }

  /** A form closed: what was asked for meanwhile can show. */
  settled(cx) {
    if (!this.asked.value) this.left();
    cx.notify();
  }

  /** From the first press on, a row does not move under the pointer. */
  hold() {
    if (this.order.length === 0) this.order = ordered(Object.values(this.state.value?.services ?? {})).map((one) => one.service);
  }

  close() {
    const { desk, navigation } = store.getState().views;
    if (navigation?.focus === "services") void send({ type: "view.focus", widget: "" });
    if (desk?.left_tab === "services") void send({ type: "view.left_tab", tab: "sessions", keep_layout: true });
  }

  /** Why there are none to see. A draw may not ask, so a timer does, which is this view's own. */
  arrive() {
    if (!this.stale) return;
    this.stale = false;
    this.cx.timer.after(0, () => void this.look());
  }

  async look() {
    const { visit } = this;
    if (!this.state.value || this.state.value.services || this.state.value.offline) return;
    const ended = await command({ type: "service.list" });
    if (visit !== this.visit) return;
    this.problem = whyNot(ended);
    this.cx.notify();
  }

  // ---- what it does ----

  /** One command for a service at a time. @param {string} id @param {Request[]} requests */
  act(id, ...requests) {
    if (this.busy.has(id)) return;
    this.hold();
    this.busy.add(id);
    this.refused = null;
    this.cx.notify();
    const { visit } = this;
    void (async () => {
      for (const request of requests) {
        const ended = await command(request);
        if (went(ended)) continue;
        const [why, lift] = [whyNot(ended), ended.end === "refused" ? ended.refusal.lift : undefined];
        const switches = /** @type {(keyof typeof SWITCHES)[]} */ (lift ? [lift.setting, ...lift.also].map((ref) => (ref.kind === "switch" ? ref.command : "")) : []);
        if (visit === this.visit && switches.length > 0 && switches.every((name) => SWITCHES[name])) this.refused = { id, why, switches };
        else if (why) toast(why, ended.end === "unknown" ? "warning" : "danger");
        break;
      }
      this.busy.delete(id);
      this.cx.notify();
    })();
  }

  /** Goes on reading a log from where it was, until it is closed or another one or the page is left. @param {Log} log */
  async read(log) {
    if (this.log !== log) return;
    let wait = FOLLOW_MS;
    const s = store.getState();
    if (!isOffline(s) && online(s.views, log.id)) {
      const ended = await command({ type: "service.logs", service: log.id, ...(log.at && { after: log.at }) });
      if (this.log !== log) return;
      if (ended.end === "refused" || (ended.end === "not_run" && !["offline", "link_lost"].includes(ended.why))) {
        return (log.error = whyNot(ended) || "Its log couldn't be read."), this.cx.notify();
      }
      if (ended.end === "ok") {
        const { reply } = ended;
        const news = log.text === null || reply.text !== "" || reply.gap;
        append(log, reply);
        if (reply.after) wait = 0;
        if (news) this.cx.notify();
      }
    }
    this.cx.timer.after(wait, () => void this.read(log));
  }

  /** The text that runs, or the new one of a file that changed: saving it is what approves it. @param {Context} cx @param {Service} [one] */
  edit(cx, one) {
    const turn = ++this.turn;
    const begin = (/** @type {Edited} */ edited) => {
      Object.assign(this, { edited, sending: false, refusal: "" });
      this.text.set_value(edited.text);
      this.editor.set_dirty(false);
      this.editor.open();
    };
    if (!one) begin({ id: "", name: "", text: TEMPLATE, changed: false });
    else
      cx.spawn(async (cx) => {
        const ended = await send({ type: "service.list", service: one.service });
        if (turn !== this.turn || ended.end !== "ok") return;
        const { text, services } = ended.reply;
        if (!text) return toast("Its text can't be read from here.", "danger");
        const changed = text.file !== undefined;
        begin({ id: one.service, name: nameOf(one), text: text.file ?? text.approved, changed, ...(!changed && { hash: services[0]?.hash }) });
        cx.notify();
      });
    cx.notify();
  }

  save(cx) {
    const v = this.state.value ?? read(store.getState());
    const { turn, edited } = this;
    if (this.sending || !edited || !may(v, "service.save") || (edited.id && !online(v, edited.id))) return;
    const { id, hash } = edited;
    const toml = this.text.value();
    Object.assign(this, { sending: true, refusal: "" });
    cx.spawn(async (cx) => {
      const ended = await command({ type: "service.save", toml, ...(id && { service: id }), ...(hash && { hash }) });
      if (turn !== this.turn) return;
      this.sending = false;
      if (ended.end !== "ok") {
        this.refusal = whyNot(ended);
        return cx.notify();
      }
      const { service, note, hash: saved } = ended.reply;
      this.chosen = service;
      this.showDetail = true;
      if (this.log && this.log.id !== service) this.log = null;
      const more = this.text.value() !== toml;
      this.editor.set_dirty(more);
      // it was typed on meanwhile: what was saved is what the rest is a change of
      if (more) this.edited = { id: service, name: edited.name || service, text: toml, changed: false, hash: saved };
      else this.editor.commit();
      if (note) toast(`Saved. ${note}`, "warning");
      cx.notify();
    });
    cx.notify();
  }

  // ---- drawing ----

  get compact() {
    return this.areaWidth < 640;
  }

  render() {
    // a form that is open holds a draft: it is finished first
    if (!this.asked.value && !this.isForm()) return div().hidden();
    this.arrive();
    const v = this.state.value ?? read(store.getState());
    const all = Object.values(v.services ?? {});
    const items = ordered(all, this.order).filter((one) => matches(this.search.value(), nameOf(one), one.description, one.ports?.join(" "), machineIn(v, one.service)?.name));
    const chosen = items.find((one) => one.service === this.chosen) ?? items[0];
    if (this.log?.id !== chosen?.service) this.log = null; // it is read only while it is seen
    const add = (id) => press(id, "New service", (cx) => this.edit(cx)).icon("plus").variant("primary").disabled(!may(v, "service.save")).tooltip("Keep a program running");
    const [none, how] = v.services
      ? ["No services", "Keep a program running on this Mac. Deckhand restarts it after a failure and saves its log."]
      : this.problem ? ["Services couldn't be read", this.problem] : ["Not read yet", about(v.offline, "They are listed here as soon as Deckhand has them.")];
    const page =
      all.length === 0
        ? EmptyState.new(none)
            .icon("network")
            .description(how)
            .when(!!v.services, (el) => el.action(add("services-first")))
            .when(!v.services && this.problem !== "", (el) => el.action(press("services-retry", "Try again", () => void this.look()).disabled(v.offline)))
        : this.list(items, chosen, v);
    const keep = (_, cx) => cx.stop_propagation(); // what is under the page hears nothing of the mouse
    const content = Stack.new()
      .size_full()
      .spacing("none")
      .when(v.offline && all.length > 0, (el) => el.child(Row.new().inset("lg", "sm").child(line(about(true, ""), "warning"))))
      .when(v.keep === false, (el) =>
        el.child(
          Row.new()
            .inset("lg", "sm")
            .justify("between")
            .child(line("Keep sessions running is off: services end with Deckhand, and start with it again.", "warning").flex_1().min_w_0())
            .child(press("services-keep", "Turn on", () => void send({ type: "setting.set", setting: { name: "keep_sessions", value: true } })).size("sm").disabled(!may(v, "setting.set"))),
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
      .children(this.overlays(v));
  }

  list(items, chosen, state) {
    if (this.compact && this.showDetail && chosen?.service === this.chosen) {
      return Stack.new().size_full().spacing("none")
        .child(Row.new().flex_none().inset("md", "xs").child(press("services-back", "Back to services", (cx) => {
          this.showDetail = false;
          this.log = null;
          cx.notify();
        }).icon("arrow-left").variant("ghost")))
        .child(Divider.new())
        .child(Stack.new().flex_1().min_h_0().child(this.detail(chosen, state)));
    }
    const rows = items.map((one) => this.row(one, one === chosen, state));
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

  /** @param {Service} one @param {Read} v @returns {[import("../atlas/words.js").Tone, string]} */
  status(one, v) {
    const [tone, word] = statusOf(one);
    return online(v, one.service) ? [tone, word] : ["neutral", "Offline"];
  }

  /** @param {Service} one @param {boolean} selected @param {Read} v */
  row(one, selected, v) {
    const [machine, ports] = [machineIn(v, one.service), portsOf(one)];
    const choose = (cx) => {
      this.hold();
      this.chosen = one.service;
      this.showDetail = true;
      cx.notify();
    };
    const small = (text) => Text.new(text).size("sm").ink("muted");
    return entry(
      nameOf(one),
      selected,
      choose,
      Row.new()
        .spacing("sm")
        .child(StatusPill.new(...this.status(one, v)))
        .when(!!machine, (el) => el.child(small(machine.name)))
        .when(ports !== "", (el) => el.child(small(ports).mono())),
      ...(one.changed ? [Badge.new("Review its change").tone("warning")] : []),
    );
  }

  /** @param {Service} one @param {Read} v */
  detail(one, v) {
    const { service: id, plugin } = one;
    const can = offers(one, v);
    const machine = machineIn(v, id);
    const busy = this.busy.has(id);
    const refused = this.refused?.id === id && this.refused;
    const review = one.changed || one.status === "waiting_for_review";
    const known = facts([
      ["Machine", machine?.name],
      ["Mod", plugin],
      ["Ports", portsOf(one)],
      ["Health", HEALTH[one.health]],
      ["Up since", since(one.since)],
      ["Started again", one.restarts ? plural(one.restarts, "time") : ""],
      ["Last exit", endOf(one)],
      ["Starts", STARTS[one.start]],
    ]);
    const does = (/** @type {"service.start" | "service.stop" | "service.restart"} */ type, label, icon) => press(`service-${label.toLowerCase()}`, label, () => this.act(id, { type, service: id })).icon(icon).disabled(busy);
    const starts = (type, label, icon) => does(type, label, icon).disabled(busy || can.why !== "").tooltip(can.why || `${label} ${nameOf(one)}`);
    const following = this.log?.id === id;
    const logs = (cx) => {
      this.chosen = id;
      this.showDetail = true;
      this.log = following ? null : { id, text: null, part: false, gap: false, error: "" };
      if (this.log) void this.read(this.log);
      cx.notify();
    };
    return ScrollArea.new(`service-${id}`).child(
      Stack.new()
        .inset("lg")
        .spacing("lg")
        .child(Row.new().spacing("sm").flex_wrap().child(Text.new(nameOf(one)).size("lg").weight("semibold").wrap()).child(StatusPill.new(...this.status(one, v))))
        .child(
          Row.new()
            .spacing("sm")
            .flex_wrap()
            .when(can.start, (el) => el.child(starts("service.start", "Start", "play").variant("primary")))
            .when(can.restart, (el) => el.child(starts("service.restart", "Restart", "rotate-cw")))
            .when(can.stop, (el) => el.child(does("service.stop", "Stop", "square")))
            .when(!!can.page, (el) => el.child(press("service-open", "Open", () => (this.close(), void send(can.page))).icon("external-link")))
            .when(can.logs || following, (el) => el.child(press("service-logs", following ? "Hide logs" : "View logs", logs).icon("square-terminal")))
            .when(!plugin, (el) =>
              el
                .child(
                  press("service-edit", review ? "Review change…" : "Edit…", (cx) => this.edit(cx, one))
                    .icon("pencil")
                    .variant(review ? "primary" : "secondary")
                    .disabled(!can.edit),
                )
                .child(
                  press("service-delete", "Delete…", (cx) => {
                    this.doomed = one;
                    this.confirm.open();
                    cx.notify();
                  })
                    .variant("ghost")
                    .disabled(busy || !can.remove),
                ),
            ),
        )
        .when(!!refused, (el) =>
          el.child(line(refused.why, "danger")).child(press("service-allow", refused.switches.map((name) => SWITCHES[name]).join(" and "), () => this.act(id, ...refused.switches.map((type) => /** @type {Request} */ ({ type, on: true })))).size("sm").disabled(busy || !refused.switches.every((name) => may(v, name)))),
        )
        .when(one.description, (el) => el.child(line(one.description)))
        .when(one.note, (el) => el.child(line(one.note, statusOf(one)[0] === "danger" ? "danger" : "secondary")))
        .when(can.why !== "", (el) => el.child(line(can.why, "warning")))
        .when(one.every_interface, (el) => el.child(line("Your network can reach it: it listens on every address.", "warning")))
        .when(following, (el) => el.child(this.tail(can.logs)))
        .child(Card.new().children(known)),
    );
  }

  tail(canRead) {
    const log = this.log;
    const { text, part, gap, error } = log;
    const retry = (cx) => {
      const v = read(store.getState());
      const service = v.services?.[log.id];
      if (!log.error || this.log !== log || !service || !offers(service, v).logs) return;
      log.error = "";
      void this.read(log);
      cx.notify();
    };
    return Card.new()
      .child(
        Row.new()
          .justify("between")
          .child(Row.new().flex_1().min_w_0().flex_wrap().spacing("sm").child(Text.new("Log").weight("medium")).when(!error, (el) => el.child(note(part ? "Following the latest lines" : "Following this log"))))
          .when(error, (el) => el.child(press("service-retry", "Retry", retry).size("sm").disabled(!canRead)))
          .child(IconButton.new("service-copy", "copy", "Copy the log").disabled(!text).on_click((_, cx) => (cx.write_to_clipboard(text), toast("Copied")))),
      )
      .child(Divider.new())
      .when(gap, (el) => el.child(line("Some of the log is gone: it was put aside before it was read. The place is marked.", "warning")))
      .when(error !== "", (el) => el.child(line(error, "danger")))
      .when(!!text || error === "", (el) => el.child(text ? Text.new(text.trimEnd()).size("sm").mono().wrap() : note(text === null ? "Loading service log…" : "No log output yet.")));
  }

  isForm() {
    return this.editor.is_open() || this.confirm.is_open();
  }

  /** @param {Read} v */
  overlays(v) {
    const { id = "", name = "", changed = false } = this.edited ?? {};
    const doomed = this.doomed;
    const machine = machineIn(v, id)?.name;
    const offline = v.offline || (id !== "" && !online(v, id));
    return [
      FormModal.new(this.editor, id ? `Edit ${name}${machine ? ` on ${machine}` : ""}` : "New service")
        .description("Saving approves exactly this text: Deckhand runs it as it is written, and asks again after any change.")
        .width(680)
        .submit_label("Save")
        .submitting(this.sending)
        .submit_disabled(offline || !may(v, "service.save") || !this.text.value().trim())
        .on_submit((cx) => this.save(cx))
        .on_close((_, cx) => {
          this.turn++;
          Object.assign(this, { edited: null, sending: false });
          this.settled(cx);
        })
        .when(changed, (el) => el.child(line("The file changed outside Deckhand. Review the new text below. Only the previous text is approved until you save.", "warning")))
        .child(CodeEditor.new(this.text).label("service.toml").height(360))
        .when(offline, (el) => el.child(line("Not connected: your text stays here.", "warning")))
        .when(this.refusal !== "", (el) => el.footer_action(line(this.refusal, "danger").size("sm").flex_1().min_w_0())),
      ConfirmModal.new(this.confirm, `Delete ${doomed ? nameOf(doomed) : ""}?`, "It stops, and its text, its logs and its record are removed.")
        .confirm_label("Delete service")
        .cancel_label("Keep it")
        .danger()
        .on_confirm(() => this.act(doomed.service, { type: "service.delete", service: doomed.service }))
        .on_close((_, cx) => this.settled(cx)),
    ];
  }
}
