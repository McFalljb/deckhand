// Web & Machines: Deckhand in a browser elsewhere, and whether other machines are here. Those have a window of
// their own (`modals/machines.js`).

import { InlineEditRow, Text } from "deckhand-ui";
import { copySecret, setUi, toast } from "deckhand";
import { TABS, able, described, facts, lacking, plural, when } from "./model.js";
import { beside, button, dim, group, hero, line, note, parts, pill, row, said, spot, wide } from "./parts.js";
import { remotePanels } from "./sharing.js";
import { control, setting } from "./switches.js";

/** @typedef {import("./main.js").default} Settings */
/** @typedef {import("gpui-kit").Context} Context */
/** @typedef {import("../../lib/protocol.gen.js").BrowserRow} BrowserRow */

// ---- a browser ----

/** Asks for a code. It is shown only where it was asked for: after another page, Settings anew or *Hide code*, nobody waits for it. @param {Settings} v @param {Context} cx */
function askCode(v, cx) {
  const { visits, codeGen } = v;
  if (able(v, "web.pair")) v.do(cx, { type: "web.pair" }, (reply, cx) => visits === v.visits && codeGen === v.codeGen && v.pair(cx, reply));
}

/** The code is a secret: it is on this page while it is good and the page is shown, and nowhere else. @param {Settings} v */
function pairing(v) {
  const listening = v.views.settings?.web.listening === true;
  const shown = v.pairing?.code ? v.pairing : null;
  const { left } = v;
  return [
    row(
      "web_pair",
      "Pair a browser",
      listening ? "Shows a code to type in the browser. It works once, for a short time." : v.views.settings ? "Turn web access on first." : lacking(undefined, undefined),
      beside(
        shown && button("web-pair-hide", "Hide code", (cx) => v.set(cx, { pairing: null, codeGen: v.codeGen + 1 }), { variant: "ghost" }),
        button("web-pair-go", shown ? "New code" : "Pair a device", (cx) => askCode(v, cx), { disabled: !listening || !able(v, "web.pair"), variant: shown ? "secondary" : "primary" }),
      ),
    ),
    v.pairing?.over && said(v.pairing.over),
    shown &&
      wide(
        note("1. Open this address in the browser."),
        line(Text.new(shown.address).mono(), button("web-pair-copy-address", "Copy", (cx) => cx.write_to_clipboard(shown.address), { variant: "ghost" })),
        note("2. Type this code."),
        line(Text.new(shown.code).size("xl").mono(), button("web-pair-copy-code", "Copy", () => copySecret(shown.code), { variant: "ghost" }), pill([left > 30 ? "info" : "warning", `${Math.floor(left / 60)}:${String(left % 60).padStart(2, "0")} left`])),
        note("Whoever has the code can use Deckhand as you. Copied, it is off the clipboard again after a minute."),
      ),
  ];
}

/** @param {string} text */
function isIPv4(text) {
  const parts = text.split(".");
  return parts.length === 4 && parts.every((part) => /^(0|[1-9]\d{0,2})$/.test(part) && Number(part) <= 255);
}

/** Eight groups, or fewer around one `::`; the last two can be an IPv4 address. @param {string} text */
function isIPv6(text) {
  const halves = text.split("::").map((half) => (half ? half.split(":") : []));
  const end = halves.at(-1);
  if (isIPv4(end.at(-1) ?? "")) end.splice(-1, 1, "0", "0");
  const groups = halves.flat();
  return groups.every((group) => /^[\da-f]{1,4}$/i.test(group)) && (halves.length === 1 ? groups.length === 8 : halves.length === 2 && groups.length < 8);
}

/** An IP address and a port, as the core takes one: `127.0.0.1:7433` or `[::1]:7433`. @param {string} text */
function isAddress(text) {
  const [, six, four, port] = /^(?:\[(.*)\]|([\d.]+)):(\d{1,5})$/.exec(text) ?? [];
  return (six !== undefined ? isIPv6(six) : isIPv4(four ?? "")) && Number(port) >= 1 && Number(port) <= 65535;
}

/** @param {Settings} v @param {Context} cx @param {string} address */
function listenAt(v, cx, address) {
  const may = able(v, "web.set_listen");
  if (may && (!address || isAddress(address))) return v.do(cx, { type: "web.set_listen", at: address ? { address } : { all_interfaces: true } });
  if (may) toast("Address: enter an IP address and a port, as 127.0.0.1:7433.", "danger");
  v.edits.web_listen.set_value(v.synced.web_listen ?? ""); // the row shows what was typed as if it were saved
}

/** Where it listens. What was not read, or cannot be sent, is only shown. @param {Settings} v */
function listen(v) {
  const web = v.views.settings?.web;
  const now = !web ? lacking(web, web) : !web.listen ? "Not chosen" : "address" in web.listen ? web.listen.address : "Every network";
  return spot(
    "web_listen",
    wide(
      web && able(v, "web.set_listen") ? InlineEditRow.new(v.edits.web_listen).on_save((address, cx) => void listenAt(v, cx, address.trim())) : line(dim("Address").flex_1().min_w_0(), dim(now)),
      web?.listen && "all_interfaces" in web.listen && note("It listens on every network this Mac is on.", "warning"),
      note("Where it listens: an IP address and a port. Empty is every network this Mac is on."),
    ),
  );
}

/** @param {Settings} v @param {BrowserRow} browser @param {number} i */
const device = (v, { device, name, paired, seen, connected, this_one }, i) =>
  spot(
    i === 0 && "web_devices",
    row(
      `device-${device}`,
      name || "A browser",
      facts(`Paired ${when(paired / 1000)}`, `Last seen ${when((seen ?? 0) / 1000)}`),
      beside(
        this_one ? pill(["info", "This browser"]) : connected && pill(["success", "Connected"]),
        button(`device-${device}-revoke`, "Revoke…", (cx) => v.confirm(cx, { title: `Revoke ${name || "this browser"}?`, message: "It is signed out now, and has to be paired again.", label: "Revoke", command: { type: "web.revoke", device } }), { disabled: !able(v, "web.revoke") }),
      ),
    ),
  );

/** @param {Settings} v */
function browser(v) {
  const web = v.views.settings?.web;
  /** @type {["neutral" | "success" | "danger" | "info", string]} */
  const state = !web ? ["neutral", lacking(web, web)] : !web.on ? ["neutral", "Off"] : web.problem ? ["danger", "Could not start"] : web.listening ? ["success", "Listening"] : ["info", "Starting…"];
  const address = (web?.on && web.address) || "";
  return [
    group(
      "",
      "",
      hero("web_access", { icon: "globe", title: "Web access", about: address || "Use Deckhand from a phone or another computer.", mono: address !== "", state }, control(v, "web_access", !able(v, "web.set_access"))),
      web?.on && web.problem && said(web.problem),
      pairing(v),
      listen(v),
      said(described("web_access").hint),
    ),
    group(
      "Paired browsers",
      "",
      !web?.browsers.length && spot("web_devices", said(web ? "None. A browser is here once it is paired." : lacking(web, web))),
      web?.browsers.map((one, i) => device(v, one, i)),
    ),
  ];
}

// ---- machines ----

/** @param {Settings} v */
function machines(v) {
  const { settings, workspaces } = v.views;
  const count = workspaces?.machines.length ?? 0;
  const some = !workspaces ? lacking(workspaces, workspaces) : count > 0 ? `${plural(count, "machine")}.` : "None yet.";
  const show = button("machines-show", "Open Machines", () => (v.leave(), setUi({ machines_open: true })), { icon: "server" });
  return [
    group(
      "Machines",
      "Work on another computer, from here.",
      setting(v, "remote_machines", { disabled: !able(v, "machine.set_enabled") }),
      spot("machine_add", row("machines", "Your machines", settings?.machines_on === false && count > 0 ? `${some} Off, so Deckhand connects to none of them.` : some, show)),
    ),
    group("The other way", "", setting(v, "machines_reachable", { disabled: !able(v, "machine.set_reachable") })),
    remotePanels(v),
  ];
}

/** @param {Settings} v */
export const web = (v) => [parts("web-kinds", TABS.web, v.tab, (tab, cx) => v.turn(cx, { tab })), [browser, machines][v.tab](v)];
