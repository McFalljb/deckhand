// The dialogs over the work: the projects, the chats, the machines, the Fleet, the usage, the notifications and a
// message to an agent. Each is asked for with a field of `ui` (`setUi({ fleet_open: true })`) or by the core's
// focus, and gives both back when it closes. Nobody is taken away from the session on screen; closed, they draw nothing and watch nothing.

import { View } from "gpui-kit";
import { Stack } from "deckhand-ui";
import { setUi, store } from "deckhand";
import { follow } from "../sidebar/act.js";
import { Chats } from "./chats.js";
import { Fleet } from "./fleet.js";
import { Machines } from "./machines.js";
import { Message } from "./message.js";
import { Notifications } from "./notifications.js";
import { send } from "./parts.js";
import { Projects } from "./projects.js";
import { Usage } from "./usage.js";

/** Each dialog by its name: `ui.<name>_open` asks for it, and so does this focus of the core's. */
export const FOCUS = { projects: "picker:projects", chats: "picker:chats", machines: "settings:machines", fleet: "fleet", usage: "usage", notifications: "notifications" };
/** A message is the window's own: the core has no focus for it. */
const NAMES = [...Object.keys(FOCUS), "message"];
/** A focus that is on a part of one: the machines' form. */
const PART = { "settings:machine_add": "settings:machines" };

/** Who asks for one, a bit each: 1 is the field, 2 this window's focus as the core has it. @param {import("./parts.js").State} s @param {string} name */
export function askers(s, name) {
  const focus = s.views.navigation?.focus ?? "";
  return (s.ui[`${name}_open`] === true ? 1 : 0) | ((PART[focus] ?? focus) === FOCUS[name] ? 2 : 0);
}

export default class Modals extends View {
  init(_, cx) {
    this.open = new Set();
    this.cancelling = new Set();
    this.pages = { projects: new Projects(this, cx), chats: new Chats(this), machines: new Machines(this), fleet: new Fleet(this), usage: new Usage(this), notifications: new Notifications(this), message: new Message(this) };
    for (const name of NAMES) {
      let before = 0;
      const asked = (now) => {
        // by one that did not ask yet: the core may still tell of the focus that was just given back
        if (now & 1) this.cancelling.delete(name);
        if ((now & 2) && !this.cancelling.has(name) && store.getState().ui[`${name}_pending`] === true) {
          Promise.resolve().then(() => setUi({ [`${name}_pending`]: null }));
        }
        if ((now & ~before) && !(this.cancelling.has(name) && (now & 1) === 0)) this.show(name);
        else if (now === 0) this.end(name);
        before = now;
      };
      asked(follow((s) => askers(s, name), asked).value);
    }
  }

  /**
   * `read` while the dialog is open, else nothing: what a closed one has never draws this again.
   * @template T
   * @param {string} name
   * @param {(s: import("./parts.js").State) => T} read
   */
  whileOpen(name, read) {
    return (/** @type {import("./parts.js").State} */ s) => (this.open.has(name) || askers(s, name) > 0 ? read(s) : null);
  }

  show(name) {
    if (this.open.has(name)) return;
    this.open.add(name);
    this.pages[name].modal.open();
    this.pages[name].opened?.();
  }

  /** It is closed, by whomever: its own layer goes, and what asked for it. */
  end(name) {
    if (!this.open.delete(name)) return;
    const state = store.getState();
    const [page, asked, pending] = [this.pages[name], askers(state, name), state.ui[`${name}_pending`] === true];
    page.closed?.();
    page.modal.dismiss();
    if ((asked & 1) || pending) setUi({ ...(asked & 1 ? { [`${name}_open`]: null } : {}), ...(pending ? { [`${name}_pending`]: null } : {}) });
    if ((asked & 2) || pending) {
      if (pending && !(asked & 2)) this.cancelling.add(name);
      void send({ type: "view.focus", widget: "" }).finally(() => this.cancelling.delete(name));
    }
  }

  /** Closes one for what is done next. The focus is given back before that, which may take it again. */
  leave(name, next) {
    this.end(name);
    next();
  }

  render(cx) {
    const open = NAMES.filter((name) => this.open.has(name));
    // what a page asks for is beside its dialog, not in it: Enter there is not the dialog's
    return Stack.new()
      .children(open.map((name) => this.pages[name].draw(cx).on_close(() => this.end(name))))
      .children(open.flatMap((name) => this.pages[name].prompt?.draw() ?? []))
      .when(this.open.has("machines"), (stack) => stack.child(this.pages.machines.discardPrompt()));
  }
}
