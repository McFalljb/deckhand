// The bar over everything, one line for each thing the user has to know now: the link to the core, the
// session holder, Deckhand's own update, settings that cannot be read. With nothing to say it is
// empty and takes no space.

import { View } from "gpui-kit";
import { Button, Divider, Icon, IconButton, Panel, Row, Stack, Text } from "deckhand-ui";
import { command, run, toast, watch } from "deckhand";
import { shallow } from "../../lib/store.js";

/**
 * What is said while there is no link. `offline` is the window's word for having given up
 * (`ConnectionState::said`, window/src/app.rs). It does not dial again by itself then: the user tries again, and
 * what else can be done is asked by the window. Nor does it after another viewer took the desk: only the user takes it back.
 */
const LINK = {
  reconnecting: { tone: "warning", icon: "refresh-cw", title: "Reconnecting to Deckhand's core…" },
  offline: { tone: "danger", icon: "circle-x", title: "Not connected to Deckhand's core", again: "Open Deckhand again to connect." },
  viewed_elsewhere: { tone: "info", icon: "eye", title: "Viewed elsewhere", again: "Your sessions keep running.", back: true },
};
LINK.disconnected = LINK.offline;

export default class UpdateBar extends View {
  init() {
    this.core = watch((s) => s.ui.core, shallow);
    this.integrated = watch((s) => !!s.ui.traffic_lights);
    this.holderLost = watch((s) => s.desk.holder_lost === true);
    this.offer = watch((s) => s.settings.updates, shallow);
    this.warnings = watch(
      (s) => ({
        harnesses: s.settings.project_harnesses_invalid ? "Project harness settings can't be read" : "",
        notes: s.atlas.notes_warning ?? "",
      }),
      shallow,
    );
    /** The warnings the user has seen, by name: another text is another warning. */
    this.dismissed = {};
    /** The command that is on its way. */
    this.sending = "";
  }

  send(cx, /** @type {import("deckhand").Command} */ request) {
    this.sending = request.type;
    cx.notify();
    cx.spawn(async (cx) => {
      const { ok, error, needs_confirmation } = await command(request);
      if (!ok && !needs_confirmation) toast(error || "Deckhand could not do that", "danger");
      this.sending = "";
      cx.notify();
    });
  }

  /**
   * A button that sends a command without arguments.
   * @param {"holder_recover" | "update_download" | "update_install" | "update_later" | "update_skip"} type
   * @param {string} label
   * @param {"primary" | "secondary" | "ghost"} variant
   */
  does(type, label, variant = "secondary") {
    return Button.new(type).label(label).size("sm").variant(variant).loading(this.sending === type).disabled(this.sending !== "" && this.sending !== type).on_click((_, cx) => this.send(cx, { type }));
  }

  line({ tone, icon, title, detail = "" }, actions) {
    return Panel.new()
      .child(
        Row.new()
          .spacing("sm")
          .when(this.integrated.value, (row) => row.min_h(44))
          .inset("md", "xs")
          .child(Icon.new(icon).ink(tone))
          .child(Row.new().flex_1().min_w_0().flex_wrap().spacing("xs")
            .child(Text.new(title).weight("medium").wrap())
            .when(!!detail, (row) => row.child(Text.new(detail).size("sm").ink("secondary").wrap().flex_1().flex_basis(220).min_w_0())))
          .children(actions),
      )
      .child(Divider.new());
  }

  /** Nothing else is said with it: the rest is from before the link was lost, and cannot be acted on. */
  link() {
    const { state, detail } = /** @type {any} */ (this.core.value) ?? {};
    const said = LINK[state];
    if (!said) return null;
    const { again, back, ...rest } = said;
    const actions = again ? [Button.new("quit").label("Quit Deckhand").size("sm").on_click(() => run("quit"))] : [];
    if (again && !back) actions.push(Button.new("connect-again").label("Try Again").size("sm").variant("primary").on_click(() => run("connect_again")));
    if (back) actions.push(Button.new("take-back").label("Take Back").size("sm").variant("primary").tooltip("Show your sessions here again").on_click(() => run("take_back")));
    return this.line({ ...rest, detail: [detail, again].filter(Boolean).join(". ") }, actions);
  }

  holder() {
    if (!this.holderLost.value) return [];
    return [this.line({ tone: "warning", icon: "triangle-alert", title: "Session holder disconnected", detail: "New tabs stop when Deckhand's core does." }, [this.does("holder_recover", "Restart session holder", "primary")])];
  }

  /** `settings.updates`: `phase` is none, checking, downloading, ready, failed or installed. */
  updates() {
    const { phase, latest, offered, dismissed, message, effects, can_install, cannot } = /** @type {any} */ (this.offer.value) ?? {};
    const version = `Deckhand ${latest ?? ""}`.trim();
    if (phase === "downloading") return [this.line({ tone: "info", icon: "arrow-down", title: `Downloading ${version}…` }, [])];
    if (dismissed || !(offered || phase === "ready")) return [];
    const later = this.does("update_later", "Later", "ghost").tooltip("Hide this until the next offer");
    if (phase === "ready") {
      const install = this.does("update_install", "Restart to Update", "primary");
      if (can_install === false) install.disabled(true);
      return [this.line({ tone: "success", icon: "circle-check", title: `${version} is ready`, detail: can_install === false ? cannot : effects }, [later, install])];
    }
    const failed = phase === "failed";
    const about = failed ? { tone: "danger", icon: "triangle-alert", title: "The update failed", detail: message } : { tone: "accent", icon: "arrow-down", title: `${version} is available` };
    return [this.line(about, [this.does("update_skip", "Skip this version", "ghost"), later, this.does("update_download", failed ? "Retry" : "Download", "primary")])];
  }

  settings() {
    const texts = this.warnings.value;
    const open = { harnesses: ["Open Settings", "settings"], notes: ["Open Atlas", "atlas_tab_chat"] };
    return Object.keys(open)
      .filter((name) => texts[name] && this.dismissed[name] !== texts[name])
      .map((name) => {
        const [label, action] = open[name];
        return this.line({ tone: "warning", icon: "triangle-alert", title: texts[name] }, [
          Button.new(`open-${name}`).label(label).size("sm").on_click(() => run(action)),
          IconButton.new(`dismiss-${name}`, "close", "Dismiss").size("sm").on_click((_, cx) => {
            this.dismissed[name] = texts[name];
            cx.notify();
          }),
        ]);
      });
  }

  render() {
    const link = this.link();
    return Stack.new().children(link ? [link] : [...this.holder(), ...this.updates(), ...this.settings()]);
  }
}
