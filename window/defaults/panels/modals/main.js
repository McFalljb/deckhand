// The dialogs over the work: the projects, the chats, the Fleet, the usage and the notifications. Each is
// asked for with a field of `ui` (`setUi({ fleet_open: true })`) or by the core's focus, and gives both back
// when it closes. Nobody is taken away from the session on screen; closed, they draw nothing and watch nothing.

import { View } from "gpui-kit";
import { Stack } from "deckhand-ui";
import { setUi, store } from "deckhand";
import { follow, send } from "../sidebar/act.js";
import { Chats } from "./chats.js";
import { Fleet } from "./fleet.js";
import { Notifications } from "./notifications.js";
import { Projects } from "./projects.js";
import { Usage } from "./usage.js";

/** Each dialog by its name: `ui.<name>_open` asks for it, and so does this focus of the core's. */
export const FOCUS = { projects: "picker:projects", chats: "picker:chats", fleet: "fleet", usage: "usage", notifications: "notifications" };
const NAMES = Object.keys(FOCUS);

/** Who asks for one, a bit each: 1 is the field, 2 the core's focus, which has its target apart or in its name. */
export function askers(s, name) {
  const { focus_widget: widget, focus_target: target } = s.navigation;
  return (s.ui[`${name}_open`] === true ? 1 : 0) | ([widget, target].filter(Boolean).join(":") === FOCUS[name] ? 2 : 0);
}

export default class Modals extends View {
  init(_, cx) {
    this.open = new Set();
    this.pages = { projects: new Projects(this, cx), chats: new Chats(this), fleet: new Fleet(this), usage: new Usage(this), notifications: new Notifications(this) };
    for (const name of NAMES) {
      let before = 0;
      const asked = (now) => {
        // by one that did not ask yet: the core may still tell of the focus that was just given back
        if (now & ~before) this.show(name);
        else if (now === 0) this.end(name);
        before = now;
      };
      asked(follow((s) => askers(s, name), asked).value);
    }
  }

  /** `read` while the dialog is open, else nothing: what a closed one has never draws this again. */
  whileOpen(name, read) {
    return (s) => (this.open.has(name) || askers(s, name) > 0 ? read(s) : null);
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
    const [page, asked] = [this.pages[name], askers(store.getState(), name)];
    page.closed?.();
    page.modal.dismiss();
    if (asked & 1) setUi({ [`${name}_open`]: null });
    if (asked & 2) void send({ type: "set_focus", widget: "" });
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
      .children(open.flatMap((name) => this.pages[name].prompt?.draw() ?? []));
  }
}
