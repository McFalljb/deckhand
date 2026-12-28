// The machines Deckhand works on: how each is, what gets it on, and one more. Off, they are kept, and this is
// where they are turned on.

import { Button, ConfirmModal, Icon, IconButton, Input, InputState, OverlayState, Row, Stack, StatusPill, Text } from "deckhand-ui";
import { command, store, toast, watch } from "deckhand";
import { shallow } from "../../lib/store.js";
import { connect, openPage, rename, repair, repairable } from "../overlays/machines.js";
import { went, whyNot } from "../settings/model.js";
import { count, follow } from "../sidebar/act.js";
import { body, empty, frame, group, header, inside, page, row } from "./chrome.js";
import { Ask, about, isOffline, machineOf, may, note, send, shows, words } from "./parts.js";

/** @typedef {import("./parts.js").State} State */
/** @typedef {import("./parts.js").Context} Context */
/** @typedef {import("./parts.js").Tone} Tone */
/** @typedef {import("../overlays/machines.js").Request} Request */
/** @typedef {import("../../lib/protocol.gen.js").MachineRow} MachineRow */
/** @typedef {import("../../lib/protocol.gen.js").MachineState} MachineState */

/** How the systems are called; the core has their own words. */
const SYSTEMS = { darwin: "macOS", macos: "macOS", linux: "Linux" };
/** How a machine is. @type {Record<MachineState, [Tone, string]>} */
const STATES = {
  here: ["success", "This Mac"], online: ["success", "Online"], connecting: ["info", "Connecting…"], reconnecting: ["info", "Reconnecting…"], stale: ["warning", "Not answering"], offline: ["neutral", "Offline"], updating: ["info", "Updating…"],
  needs_login: ["warning", "Needs you to log in"], needs_update: ["warning", "Needs an update"], not_installed: ["warning", "Not installed"], refused: ["danger", "Refused"], unsupported: ["danger", "Not supported"],
};
/** What its button does, where that is always the same. What pairs it again (`repair`) is asked about first, whatever it is called. @type {Partial<Record<MachineState, ["connect" | "repair", string]>>} */
const WAYS = { offline: ["connect", "Connect"], stale: ["connect", "Connect"], refused: ["connect", "Try again"], needs_login: ["repair", "Log in…"], not_installed: ["repair", "Install…"] };
/** Where *Repair* is offered beside that: nothing else may reach it. @type {MachineState[]} */
const REPAIRED = ["offline", "stale", "refused", "needs_update"];

const read = shows("settings", "workspaces", "sessions", "actions");
/** @typedef {ReturnType<typeof read>} Read */

/** The core's focus asks for the form too (the action `machine_add`). @param {State} s */
const adds = (s) => s.views.navigation?.focus === "settings:machine_add";

export class Machines {
  constructor(host) {
    this.host = host;
    this.modal = OverlayState.new("modal");
    this.ask = new Ask();
    this.sure = OverlayState.new("modal");
    this.discard = OverlayState.new("modal");
    this.next = () => {};
    /** The machine that is to be paired again, once the user says so. @type {MachineRow["machine"] | ""} */
    this.repairing = "";
    follow((s) => (this.repairing !== "" && !repairable(s.views, this.repairing) ? Symbol() : null), (gone) => gone && this.unasked());
    /** What is drawn beside the dialog, for Enter there is not the dialog's. */
    this.prompt = { draw: () => [this.ask.draw(), ...this.question()] };
    /** The machines that something is sent for. */
    this.busy = new Set();
    this.adding = false; // the form is asked for; without any machine it is there anyway
    /** The form as it is now. Left, sent or closed it is another one, which an answer to this one leaves alone. */
    this.form = { sending: false, problem: "" };
    this.target = InputState.new("user@host");
    this.name = InputState.new("Taken from the address");
    for (const field of [this.target, this.name]) {
      field.on("change", (_, cx) => {
        this.form.problem = "";
        this.edited();
        cx.notify();
      });
    }
    /** @type {{ readonly value: Read }} */
    this.state = watch(host.whileOpen("machines", read), shallow);
    follow(adds, (asked) => asked && this.modal.is_open() && this.add());
  }

  opened() {
    if (adds(store.getState()) || this.first) this.add();
  }

  closed() {
    this.ask.modal.dismiss();
    this.unasked();
    this.fresh();
  }

  /** Takes back the question whether to pair a machine again. */
  unasked() {
    this.repairing = "";
    this.sure.dismiss();
  }

  /** Whether something is typed in the form. */
  get draft() {
    return [this.target, this.name].some((field) => field.value() !== "");
  }

  /** What is typed is asked about before it is lost. */
  edited() {
    this.modal.set_dirty(this.draft);
  }

  /** Like Escape, but only leave this layer, never another dialog above it. */
  beforeLeaving(next) {
    if (!this.draft) return next();
    this.next = next;
    this.discard.open();
  }

  close = () => this.beforeLeaving(() => this.host.end("machines"));

  discardPrompt() {
    return ConfirmModal.new(this.discard, "Discard changes?", "The address and name you entered will be cleared.")
      .cancel_label("Keep editing").confirm_label("Discard").danger()
      .on_confirm((cx) => {
        this.next();
        cx.notify();
      });
  }

  /** The form is done with, however it ended. */
  fresh() {
    this.discard.dismiss();
    this.next = () => {};
    Object.assign(this, { adding: false, form: { sending: false, problem: "" } });
    for (const field of [this.target, this.name]) field.set_value("");
    this.edited();
  }

  /** The first machine is still to be added. */
  get first() {
    const { settings, workspaces } = store.getState().views;
    return settings?.machines_on === true && workspaces?.machines.length === 0;
  }

  /** Whether this can be sent now, by what the core shows at this moment. @param {Request["type"]} type */
  can(type) {
    return may(read(store.getState()), type);
  }

  add() {
    this.adding = true;
    this.target.focus();
  }

  typed() {
    return [this.target, this.name].map((field) => field.value().trim());
  }

  /** Adds what was typed. The form stays with the reason when the core refuses it, and with what was typed since. */
  submit(/** @type {Context} */ cx) {
    const [[target, name], { form }] = [this.typed(), this];
    if (!target || form.sending) return;
    if (!this.can("machine.pair")) {
      form.problem = isOffline(store.getState()) ? "Not connected. What you typed stays here." : "Not allowed right now.";
      return cx.notify();
    }
    Object.assign(form, { sending: true, problem: "" });
    cx.notify();
    cx.spawn(async (cx) => {
      const ended = await command({ type: "machine.pair", target, ...(name && { name }) });
      const why = whyNot(ended);
      if (form !== this.form) return void (why && toast(why, "danger"));
      form.sending = false;
      const same = shallow([target, name], this.typed());
      if (!went(ended)) {
        if (same) form.problem = why;
        else if (why) toast(why, "danger");
      } else if (same) {
        this.fresh();
        const tab = ended.end === "ok" && ended.reply.tab;
        if (tab) this.host.leave("machines", () => void send({ type: "tab.focus", tab })); // ssh asks something there
      }
      cx.notify();
    });
  }

  /** Turns machines on. Without any yet, the form for the first has the keyboard then. */
  turnOn(/** @type {Context} */ cx) {
    const { form } = this;
    this.run(cx, "on", { type: "machine.set_enabled", on: true }, () => form === this.form && this.first && this.add());
  }

  /** Sends one for a machine, unless one for it is under way. `then`: when it was done, and this is still open as it was. @param {Context} cx @param {string} key @param {Request} request @param {() => unknown} [then] */
  run(cx, key, request, then) {
    if (this.busy.has(key) || !this.can(request.type)) return;
    const { form } = this;
    this.busy.add(key);
    cx.notify();
    cx.spawn(async (cx) => {
      const ended = await send(request);
      this.busy.delete(key);
      if (went(ended) && form === this.form && this.modal.is_open()) then?.();
      cx.notify();
    });
  }

  /** Asks before a machine is paired again: its key is another one then. */
  repair(/** @type {Context} */ cx, /** @type {MachineRow} */ { machine }) {
    this.repairing = machine;
    this.sure.open();
    cx.notify();
  }

  /** That question, by how the machine is now. */
  question() {
    const one = repairable(store.getState().views, this.repairing);
    if (!one) return [];
    const { title, message, yes, command } = repair(one);
    const pair = (/** @type {Context} */ cx) => {
      const { adding } = this;
      // to log in is done in a shell tab, over which this would be; but the form stays, if it was opened since or something is typed in it
      this.run(cx, one.machine, command, () => one.state === "needs_login" && adding === this.adding && !this.draft && this.host.end("machines"));
    };
    return [ConfirmModal.new(this.sure, title, message).confirm_label(yes).danger().on_confirm(pair).on_close(() => void (this.repairing = ""))];
  }

  // ---- drawing ----

  /** What a machine's one button does: its name, its command's name, and what a click does. @param {MachineRow} one @returns {[string, Request["type"], (cx: Context) => void] | undefined} */
  way(one) {
    const { machine, state } = one;
    if (state === "updating") {
      // over the link where there is one, else over ssh: the row does not say which of them it is
      const type = one.core ? "machine.update" : "machine.repair";
      return ["Cancel", type, (cx) => this.run(cx, `${machine} cancel`, { type, machine, cancel: true })];
    }
    if (one.can_update && ["online", "needs_update"].includes(state)) return ["Update", "machine.update", (cx) => this.run(cx, machine, { type: "machine.update", machine })];
    const [does, label] = WAYS[state] ?? [];
    if (does === "repair") return [label, "machine.repair", (cx) => this.repair(cx, one)];
    return does && [label, "machine.connect", (cx) => this.run(cx, machine, connect(one))];
  }

  /** @param {Read} v @param {MachineRow} one @param {number} sessions */
  machine(v, one, sessions) {
    const { machine: id, name, state, os, arch, version, address, problem, said, doing, can_update } = one;
    const [way, [tone, label]] = [this.way(one), STATES[state]];
    const off = (/** @type {Request["type"]} */ type) => !may(v, type) || this.busy.has(type.startsWith("machine.") && state === "updating" ? `${id} cancel` : id);
    const why = [problem, state === "needs_update" && can_update === false && "Update Deckhand on that machine: this one did not install it there."].filter(Boolean).join(" ");
    const tool = (what, icon, tip, /** @type {Request["type"]} */ type, /** @type {(cx: Context) => void} */ go, disabled = false) => IconButton.new(`machines-${what}-${id}`, icon, tip).size("sm").disabled(disabled || off(type)).on_click((_, cx) => go(cx));
    return Row.new()
      .align("start")
      .spacing("md")
      .inset("lg", "md")
      .child(Stack.new().flex_none().inset("none", "xxs").child(Icon.new("server").ink(state === "online" ? "success" : "muted")))
      .child(
        Stack.new()
          .flex_1()
          .min_w_0()
          .spacing("xxs")
          .child(Row.new().spacing("sm").child(Text.new(name).weight("medium").min_w_0()).child(StatusPill.new(tone, doing || label).flex_none()))
          .child(note(words(address, version && `Deckhand ${version}`, [SYSTEMS[os.toLowerCase()] ?? os, arch].filter(Boolean).join(" "), sessions > 0 && count(sessions, "session"))))
          .when(why !== "", (part) => part.child(Text.new(why).size("sm").ink(["warning", "danger"].includes(tone) ? "warning" : "secondary").wrap()))
          .when(!!said, (part) => part.child(Text.new(said).size("xs").ink("muted").mono().wrap())),
      )
      .when(!!way, (line) => line.child(Button.new(`machines-act-${id}`).label(way[0]).size("sm").disabled(off(way[1])).on_click((_, cx) => way[2](cx))))
      // where the button is for something else, it can have been put right on that machine
      .when(["needs_login", "not_installed", "needs_update", "unsupported"].includes(state), (line) => line.child(tool("again", "refresh-cw", `Connect to ${name} again`, "machine.connect", (cx) => this.run(cx, id, connect(one)))))
      .when(REPAIRED.includes(state), (line) => line.child(tool("repair", "wrench", `Repair ${name} over ssh…`, "machine.repair", (cx) => this.repair(cx, one))))
      .child(tool("page", "globe", `Open a web page of ${name}…`, "machine.open_page", (cx) => this.ask.open(cx, openPage(one, this.close)), state !== "online"))
      .child(tool("rename", "pencil", `Rename ${name}…`, "machine.rename", (cx) => this.ask.open(cx, rename(one))))
      .child(tool("remove", "trash", `Remove ${name}…`, "machine.remove", (cx) => this.run(cx, id, { type: "machine.remove", machine: id })));
  }

  /** `first`: there is no machine yet, and so nothing to go back to. @param {Read} v @param {boolean} first */
  addForm(v, first) {
    const { sending, problem } = this.form;
    const field = (label, state, hint) => Stack.new().spacing("xs").flex_1().min_w(200).child(Text.new(label).weight("medium")).child(Input.new(state).label(label).invalid(state === this.target && problem !== "")).child(note(hint).wrap());
    const cancel = Button.new("machines-cancel").label("Cancel").on_click((_, cx) => {
      this.beforeLeaving(() => this.fresh());
      cx.notify();
    });
    return group(
      first ? "Add your first machine" : "Add a machine",
      0,
      inside(
        first && note("Connect to a Mac or Linux computer using your SSH configuration. Deckhand installs itself there if needed.").wrap(),
        Row.new().align("start").spacing("md").flex_wrap().child(field("Address", this.target, "Or a name from ~/.ssh/config.")).child(field("Name", this.name, "Optional.")),
        problem && Text.new(problem).size("sm").ink("danger").wrap(),
        Row.new()
          .justify("end")
          .spacing("sm")
          .children(first ? [] : [cancel])
          .child(Button.new("machines-add-go").label("Add machine").variant("primary").loading(sending).disabled(this.typed()[0] === "" || !may(v, "machine.pair")).on_click((_, cx) => this.submit(cx))),
      ),
    );
  }

  /** Machines are off: none is connected to, and those there were are kept. @param {Read} v @param {readonly MachineRow[]} items */
  off(v, items) {
    const on = Button.new("machines-on").label("Turn on machines").variant("primary").disabled(!may(v, "machine.set_enabled") || this.busy.has("on")).on_click((_, cx) => this.turnOn(cx));
    return [
      empty("server", "Machines are off", items.length > 0 ? "Deckhand connects to none of them." : "Turn them on to run agents on another computer, and work with them from here.", on),
      items.length > 0 && group("Kept", items.length, items.map(({ name, address = "" }) => row({ icon: Icon.new("server").ink("muted"), name, about: address }, StatusPill.new("neutral", "Off")))),
    ];
  }

  draw(cx) {
    const v = this.state.value ?? read(store.getState());
    const items = v.workspaces?.machines ?? [];
    const known = Boolean(v.settings && v.workspaces); // (empty isn't unknown)
    const on = known && v.settings.machines_on;
    const first = on && items.length === 0;
    const form = on && (this.adding || first);
    const open = Object.values(v.sessions ?? {}).map(({ session }) => machineOf(session));
    const sessionsOn = (/** @type {string} */ id) => open.filter((machine) => machine === id).length;
    // Enter in the form adds the machine
    return frame(this.modal, "Machines", "feed")
      .submit_disabled(!form || this.form.sending || this.typed()[0] === "" || !may(v, "machine.pair"))
      .on_submit((cx) => this.submit(cx))
      .child(
        page(
          cx,
          header(cx,
            { id: "machines", icon: "server", title: "Machines", about: about(v.offline, "Remote workspaces over SSH"), count: items.length, close: this.close },
            on && !form && Button.new("machines-add").label("Add machine").icon("plus").variant("primary").disabled(!may(v, "machine.pair")).on_click((_, cx) => (this.add(), cx.notify())),
          ),
          body("machines-list", !known ? empty("server", "Loading machines…", "Waiting for the list of remote computers.") : !on ? this.off(v, items) : [
            form && this.addForm(v, first),
            items.length > 0 && group(form ? "Your machines" : "", 0, items.map((one) => this.machine(v, one, sessionsOn(one.machine)))),
          ]),
        ),
      );
  }
}
