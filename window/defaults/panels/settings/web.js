// Web & Machines: Deckhand in a browser elsewhere, and whether other machines are here. Those have a window of
// their own (`modals/machines.js`).

import { InlineEditRow, Text } from "deckhand-ui";
import { setUi } from "deckhand";
import { TABS, facts, plural, when } from "./model.js";
import { beside, button, group, hero, line, note, parts, pill, row, said, spot, wide } from "./parts.js";
import { control, setting } from "./switches.js";

// ---- a browser ----

function pairing(v) {
  const listening = v.s.web?.listening === true;
  const shown = v.pairing?.code ? v.pairing : null;
  const { left } = v;
  return [
    row(
      "web_pair",
      "Pair a browser",
      listening ? "Shows a code to type in the browser. It works once, for a short time." : "Turn web access on first.",
      beside(
        shown && button("web-pair-hide", "Hide code", (cx) => v.set(cx, { pairing: null }), { variant: "ghost" }),
        button("web-pair-go", shown ? "New code" : "Pair a device", (cx) => v.do(cx, { type: "web_pair" }, (data, cx) => v.pair(cx, data)), { disabled: !listening, variant: shown ? "secondary" : "primary" }),
      ),
    ),
    v.pairing?.over && said(v.pairing.over),
    shown &&
      wide(
        note("1. Open this address in the browser."),
        line(Text.new(shown.address ?? "").mono(), button("web-pair-copy-address", "Copy", (cx) => cx.write_to_clipboard(shown.address ?? ""), { variant: "ghost" })),
        note("2. Type this code."),
        line(Text.new(shown.code).size("xl").mono(), button("web-pair-copy-code", "Copy", (cx) => cx.write_to_clipboard(shown.code), { variant: "ghost" }), pill([left > 30 ? "info" : "warning", `${Math.floor(left / 60)}:${String(left % 60).padStart(2, "0")} left`])),
        note("Whoever has the code can use Deckhand as you."),
      ),
  ];
}

function browser(v) {
  const web = v.s.web ?? {};
  const devices = web.devices ?? [];
  /** @type {["neutral" | "success" | "danger" | "info", string]} */
  const state = !web.enabled ? ["neutral", "Off"] : web.failed ? ["danger", "Could not start"] : web.listening ? ["success", "Listening"] : ["info", "Starting…"];
  return [
    group(
      "",
      "",
      hero("web_access", { icon: "globe", title: "Web access", about: (web.enabled && web.address) || "Use Deckhand from a phone or another computer.", mono: Boolean(web.enabled && web.address), state }, control(v, "web_access")),
      pairing(v),
      spot("web_listen", wide(InlineEditRow.new(v.edits.web_listen).on_save((address, cx) => void v.do(cx, { type: "set_web_listen", address: address.trim() })), note("Where it listens: an IP address and a port. Empty is 0.0.0.0:7433, every network this Mac is on."))),
      v.item("web_access").hint && said(v.item("web_access").hint),
    ),
    group(
      "Paired browsers",
      "",
      devices.length === 0 && spot("web_devices", said("None. A browser is here once it is paired.")),
      devices.map(({ id, name, paired, last_seen, linked }, i) =>
        spot(i === 0 && "web_devices", row(
          `device-${i}`,
          name || "A browser",
          facts(`Paired ${when(paired)}`, `Last seen ${when(last_seen)}`),
          beside(
            linked && pill(["success", "Connected"]),
            button(`device-${i}-revoke`, "Revoke…", (cx) => v.confirm(cx, { title: `Revoke ${name || "this browser"}?`, message: "It is signed out now, and has to be paired again.", label: "Revoke", command: { type: "web_revoke", id } })),
          ),
        )),
      ),
    ),
  ];
}

// ---- machines ----

function machines(v) {
  const { enabled, items = [] } = v.s.machines ?? {};
  const some = items.length > 0 ? `${plural(items.length, "machine")}.` : "None yet.";
  const show = button("machines-show", "Open Machines", () => (v.leave(), setUi({ machines_open: true })), { icon: "server" });
  return [
    group("Machines", "Work on another computer, from here.", setting(v, "remote_machines"), spot("machine_add", row("machines", "Your machines", enabled === false && items.length > 0 ? `${some} Off, so Deckhand connects to none of them.` : some, show))),
    group("The other way", "", setting(v, "machines_reachable")),
  ];
}

export const web = (v) => [parts("web-kinds", TABS.web, v.tab, (tab, cx) => v.turn(cx, { tab })), [browser, machines][v.tab](v)];
