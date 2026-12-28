// The machines Deckhand works on over ssh: how each is, what gets it on, and one more. Off, they are kept,
// and this is where they are turned on.

import { Button, ConfirmModal, Icon, IconButton, Input, InputState, OverlayState, Row, Stack, StatusPill, Text } from "deckhand-ui";
import { command, store, watch } from "deckhand";
import { shallow } from "../../lib/store.js";
import { count, follow, send } from "../sidebar/act.js";
import { Prompt } from "../sidebar/dialogs.js";
import { machinePage, renameMachine } from "../sidebar/menus.js";
import { machineCommand, machineTone } from "../sidebar/model.js";
import { body, empty, frame, group, header, inside, page, row } from "./chrome.js";
import { note, words } from "./parts.js";

/** How the systems are called; the core has their own words. */
const SYSTEMS = { darwin: "macOS", linux: "Linux" };

/** The core's focus asks for the form too (the action `machine_add`). */
const adds = (s) => s.navigation.focus_widget === "settings:machine_add" || (s.navigation.focus_widget === "settings" && s.navigation.focus_target === "machine_add");

export class Machines {
  constructor(host) {
    this.host = host;
    this.modal = OverlayState.new("modal");
    this.prompt = new Prompt();
    this.question = OverlayState.new("modal");
    this.next = () => {};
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
    this.state = watch(
      host.whileOpen("machines", ({ settings, workspaces, sessions }) => ({ machines: settings.machines, allowed: workspaces.allowed, open: sessions.open })),
      shallow,
    );
    follow(adds, (asked) => asked && this.modal.is_open() && this.add());
  }

  opened() {
    if (adds(store.getState()) || this.first) this.add();
  }

  closed() {
    this.prompt.modal.dismiss();
    this.fresh();
  }

  /** What is typed is asked about before it is lost. */
  drafted = () => this.target.value() !== "" || this.name.value() !== "";

  edited() {
    this.modal.set_dirty(this.drafted());
  }

  /** Like Escape, but only leave this layer, never another dialog above it. */
  beforeLeaving(next) {
    if (!this.drafted()) return next();
    this.next = next;
    this.question.open();
  }

  close = () => this.beforeLeaving(() => this.host.end("machines"));

  discardPrompt() {
    return ConfirmModal.new(this.question, "Discard changes?", "The address and name you entered will be cleared.")
      .cancel_label("Keep editing").confirm_label("Discard").danger()
      .on_confirm((cx) => {
        this.next();
        cx.notify();
      });
  }

  /** The form is done with, however it ended. */
  fresh() {
    this.question.dismiss();
    this.next = () => {};
    Object.assign(this, { adding: false, form: { sending: false, problem: "" } });
    for (const field of [this.target, this.name]) field.set_value("");
    this.edited();
  }

  /** The first machine is still to be added. */
  get first() {
    const { enabled, items = [] } = store.getState().settings.machines ?? {};
    return enabled === true && items.length === 0;
  }

  may = (type) => this.state.value.allowed?.[type] !== false;

  add() {
    this.adding = true;
    this.target.focus();
  }

  /** Adds what was typed. The form stays with the reason when the core refuses it. */
  submit(cx) {
    const [target, name] = [this.target.value().trim(), this.name.value().trim()];
    const { form } = this;
    if (!target || form.sending) return;
    Object.assign(form, { sending: true, problem: "" });
    cx.notify();
    cx.spawn(async (cx) => {
      const { ok, error } = await command({ type: "machine_add", target, ...(name && { name }) });
      if (form !== this.form) return;
      if (ok) this.fresh();
      else Object.assign(form, { sending: false, problem: error || "Deckhand could not add it" });
      cx.notify();
    });
  }

  /** Turns machines on. Without any yet, the form for the first has the keyboard then. */
  turnOn(cx) {
    const { form } = this;
    cx.spawn(async (cx) => {
      const { ok } = await send({ type: "set_remote_machines", on: true });
      if (!ok || form !== this.form || !this.first) return;
      this.add();
      cx.notify();
    });
  }

  /** What a machine's button does. To log in is done in a shell tab, over which this would be. */
  act(request) {
    if (request.type === "machine_login") this.beforeLeaving(() => this.host.leave("machines", () => void send(request)));
    else void send(request);
  }

  // ---- drawing ----

  machine(one, sessions) {
    const { no, name, status, action, label, target, version, os, arch, why, raw } = one;
    const [request, tone] = [machineCommand(one), machineTone(one)];
    // where the button is for something else, it can have been put right on that machine
    const again = !!request && request.type !== "machine_connect" && !["online", "connecting"].includes(status) && action !== "Cancel";
    const tool = (id, icon, tip, type, go, off = false) => IconButton.new(`machines-${id}-${no}`, icon, tip).size("sm").disabled(off || !this.may(type)).on_click((_, cx) => go(cx));
    return Row.new()
      .align("start")
      .spacing("md")
      .inset("lg", "md")
      .child(Stack.new().flex_none().inset("none", "xxs").child(Icon.new("server").ink(status === "online" ? "success" : "muted")))
      .child(
        Stack.new()
          .flex_1()
          .min_w_0()
          .spacing("xxs")
          .child(Row.new().spacing("sm").child(Text.new(name).weight("medium").min_w_0()).child(StatusPill.new(tone, label || status).flex_none()))
          .child(note(words(target, version && `Deckhand ${version}`, [SYSTEMS[os] ?? os, arch].filter(Boolean).join(" "), sessions > 0 && count(sessions, "session"))))
          .when(!!why, (part) => part.child(Text.new(why).size("sm").ink(["warning", "danger"].includes(tone) ? "warning" : "secondary").wrap()))
          .when(!!raw, (part) => part.child(Text.new(raw).size("xs").ink("muted").mono().wrap())),
      )
      .when(!!request, (line) => line.child(Button.new(`machines-act-${no}`).label(action).size("sm").disabled(!this.may(request.type)).on_click(() => this.act(request))))
      .when(again, (line) => line.child(tool("again", "refresh-cw", `Connect to ${name} again`, "machine_connect", () => void send({ type: "machine_connect", no }))))
      .child(tool("page", "globe", `Open a web page of ${name}…`, "machine_open_page", (cx) => this.prompt.open(cx, machinePage(one, this.close)), status !== "online"))
      .child(tool("rename", "pencil", `Rename ${name}…`, "machine_rename", (cx) => this.prompt.open(cx, renameMachine(one))))
      .child(tool("remove", "trash", `Remove ${name}…`, "machine_remove", () => void send({ type: "machine_remove", no })));
  }

  /** `first`: there is no machine yet, and so nothing to go back to. */
  addForm(first) {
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
          .child(Button.new("machines-add-go").label("Add machine").variant("primary").loading(sending).disabled(this.target.value().trim() === "" || !this.may("machine_add")).on_click((_, cx) => this.submit(cx))),
      ),
    );
  }

  /** Machines are off: none is connected to, and those there were are kept. */
  off(items) {
    const on = Button.new("machines-on").label("Turn on machines").variant("primary").disabled(!this.may("set_remote_machines")).on_click((_, cx) => this.turnOn(cx));
    return [
      empty("server", "Machines are off", items.length > 0 ? "Deckhand connects to none of them." : "Turn them on to run agents on another computer, and work with them from here.", on),
      items.length > 0 && group("Kept", items.length, items.map(({ name, target }) => row({ icon: Icon.new("server").ink("muted"), name, about: target ?? "" }, StatusPill.new("neutral", "Off")))),
    ];
  }

  draw(cx) {
    const { machines = {}, open = [] } = this.state.value;
    const { enabled, items = [] } = machines;
    const off = enabled === false;
    const first = enabled === true && items.length === 0;
    const form = !off && (this.adding || first);
    const sessions = new Map();
    for (const s of open) if (s.machine) sessions.set(s.machine, (sessions.get(s.machine) ?? 0) + 1);
    // Enter in the form adds the machine
    return frame(this.modal, "Machines", "feed")
      .submit_disabled(!form || this.form.sending || this.target.value().trim() === "" || !this.may("machine_add"))
      .on_submit((cx) => this.submit(cx))
      .child(
        page(
          cx,
          header(cx,
            { id: "machines", icon: "server", title: "Machines", about: "Remote workspaces over SSH", count: items.length, close: this.close },
            enabled === true && !form && Button.new("machines-add").label("Add machine").icon("plus").variant("primary").disabled(!this.may("machine_add")).on_click((_, cx) => (this.add(), cx.notify())),
          ),
          body("machines-list", off ? this.off(items) : [
            !form && items.length === 0 && empty("server", "Loading machines…", "Waiting for the list of remote computers."),
            form && this.addForm(first),
            items.length > 0 && group(form ? "Your machines" : "", 0, items.map((one) => this.machine(one, sessions.get(one.no) ?? 0))),
          ]),
        ),
      );
  }
}
