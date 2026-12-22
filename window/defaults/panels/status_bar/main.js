// The bottom line: the core's link, where the window is and which columns it shows, what is unread, and
// the way to the palette and the kit gallery.

import { View } from "gpui-kit";
import { Badge, Button, Divider, Icon, IconButton, Kbd, Row, StatusPill, Text, Tooltip } from "deckhand-ui";
import { run, setUi, watch } from "deckhand";
import { send, short } from "../sidebar/act.js";
import { branchOf, gitNotes, placesOf } from "../sidebar/model.js";

/** `ui.core.state` as the window names it: its tone and its word. */
/** @type {Record<string, ["neutral" | "accent" | "success" | "warning" | "danger" | "info", string]>} */
export const CORE = {
  connected: ["success", "Connected"],
  connecting: ["accent", "Connecting"],
  reconnecting: ["warning", "Reconnecting"],
  offline: ["danger", "Disconnected"],
  disconnected: ["danger", "Disconnected"],
  viewed_elsewhere: ["info", "Viewed elsewhere"],
  snapshot: ["neutral", "Snapshot"],
};

const titled = (name) => name[0].toUpperCase() + name.slice(1);

export default class StatusBar extends View {
  init() {
    this.core = watch((s) => /** @type {any} */ (s.ui.core));
    this.ide = watch((s) => s.ui.ide_open === true);
    this.kit = watch((s) => s.ui.kit_gallery === true);
    this.left = watch((s) => s.desk.left_open === true);
    this.right = watch((s) => s.desk.right_open === true);
    this.lost = watch((s) => s.desk.holder_lost === true);
    // a session of another machine is on screen: that one's name
    this.host = watch((s) => s.workspaces.machines?.find((one) => one.no === s.desk.machine)?.name ?? s.desk.host_name ?? s.workspaces.host);
    this.place = watch((s) => {
      if (s.desk.workspace) return s.desk.workspace;
      const project = s.workspaces.items?.find((one) => one.id === s.desk.session_project);
      return project ? placesOf([project], s.workspaces.docks).get(project.id).name : "";
    });
    this.checkout = watch((s) => (s.desk.machine ? null : s.files?.worktrees?.find((one) => one.current)));
    this.jobs = watch((s) => s.jobs.unread ?? 0);
    this.atlas = watch((s) => s.atlas.unread ?? 0);
    this.atlasName = watch((s) => s.sessions.agent_name || "Atlas");
    this.notifications = watch((s) => s.notifications.unread ?? 0);
    this.theme = watch((s) => [s.settings.theme, s.settings.appearance].filter(Boolean).map(titled).join(" · "));
  }

  /** @returns {any[]} */
  where() {
    const [host, place, checkout] = [this.host.value, this.place.value, this.checkout.value];
    const word = (text) => Text.new(text).size("sm").ink("secondary");
    const parts = [];
    if (host) parts.push(Row.new().spacing("xs").min_w_0().child(Icon.new("hard-drive").size("sm").ink("muted")).child(word(host)));
    if (place) parts.push(Row.new().spacing("xs").min_w_0().child(Icon.new("folder").size("sm").ink("muted")).child(word(place).ink("primary")));
    if (place && checkout) {
      const branch = Row.new().spacing("xs").min_w_0().child(Icon.new("worktree").size("sm").ink("muted")).child(word(branchOf(checkout)).mono());
      const notes = gitNotes(checkout).join(" · ");
      parts.push(notes ? branch.child(word(notes).ink(checkout.dirty > 0 ? "warning" : "muted").flex_none()) : branch);
    }
    return parts.flatMap((part) => [Divider.new().vertical(), part]);
  }

  /** A count of what is unread; nothing while there is none. @returns {any[]} */
  unread(id, icon, label, n, open) {
    if (n === 0) return [];
    return [Button.new(`unread-${id}`).icon(icon).label(short(n)).tooltip(`${label}: ${n} unread`).size("sm").variant("ghost").on_click(open)];
  }

  render() {
    const { state, detail } = this.core.value ?? { state: "connecting", detail: "" };
    const [tone, word] = CORE[state] ?? ["neutral", titled(state || "unknown")];
    const pill = StatusPill.new(tone, word);
    const [left, right, ide, kit] = [this.left.value, this.right.value, this.ide.value, this.kit.value];
    const toggle = (id, icon, label, on, act) => IconButton.new(`toggle-${id}`, icon, `${on ? "Hide" : "Show"} the ${label}`).size("sm").selected(on).on_click(act);
    const counts = [
      ...this.unread("atlas", "bot", this.atlasName.value, this.atlas.value, () => run("ask_agent")),
      ...this.unread("jobs", "calendar", "Jobs", this.jobs.value, () => run("atlas_tab_jobs")),
      ...this.unread("notifications", "bell", "Notifications", this.notifications.value, () => run("notifications")),
    ];
    return Row.new()
      .w_full()
      .spacing("sm")
      .inset("sm", "xxs")
      .child(detail ? Tooltip.new(state === "connected" ? `Core ${detail}` : detail).flex_none().child(pill) : pill)
      .when(this.lost.value, (bar) =>
        bar
          .child(StatusPill.new("warning", "Session holder lost"))
          .child(Button.new("holder-recover").label("Recover").tooltip("Attach to the sessions again").size("sm").on_click(() => send({ type: "holder_recover" }))),
      )
      .child(Row.new().spacing("sm").flex_1().min_w_0().overflow_hidden().children(this.where()))
      .children(counts)
      .when(counts.length > 0, (bar) => bar.child(Divider.new().vertical()))
      .child(toggle("left", "panel-left", "sidebar", left, () => run("toggle_left")))
      .child(toggle("ide", "file-text", "files", ide, () => setUi({ ide_open: !ide })))
      .child(toggle("right", "panel-right", "inspector", right, () => run("toggle_right")))
      .child(Divider.new().vertical())
      .when(this.theme.value !== "", (bar) => bar.child(Badge.new(this.theme.value).flex_none()))
      .child(
        Row.new()
          .spacing("xxs")
          .child(Button.new("palette").label("Palette").size("sm").variant("ghost").on_click(() => setUi({ palette_open: true })))
          .child(Kbd.new("cmd-k")),
      )
      .child(Button.new("kit").label("Kit").tooltip("Every component a panel can use").size("sm").variant("ghost").selected(kit).on_click(() => setUi({ kit_gallery: !kit })));
  }
}
