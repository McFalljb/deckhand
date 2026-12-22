// Web & Machines: Deckhand in a browser elsewhere, and other machines here.

import { InlineEditRow, Text } from "deckhand-ui";
import { MACHINE_TONE, TABS, facts, plural, titled, when } from "./model.js";
import { beside, button, group, line, note, parts, pill, row, said, spot, wide } from "./parts.js";
import { setting } from "./switches.js";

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
        button("web-pair-go", shown ? "New code" : "Show code", (cx) => v.do(cx, { type: "web_pair" }, (data, cx) => v.pair(cx, data)), { disabled: !listening }),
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
  return [
    group(
      "Web access",
      "Use Deckhand from a phone or another computer.",
      setting(v, "web_access"),
      web.enabled && row("web-state", "Now", web.address ?? "", pill(web.failed ? ["danger", "Could not start"] : web.listening ? ["success", "Listening"] : ["info", "Starting…"])),
      spot("web_listen", wide(InlineEditRow.new(v.edits.web_listen).on_save((address, cx) => void v.do(cx, { type: "set_web_listen", address: address.trim() })), note("Where it listens: an IP address and a port. Empty is 0.0.0.0:7433, every network this Mac is on."))),
      pairing(v),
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

const askMachine = (v, cx) =>
  v.ask(cx, {
    title: "Add a machine",
    description: "Deckhand connects with your own ssh, and offers to install itself there.",
    submit: "Add machine",
    fields: [
      { key: "target", label: "Address", hint: "user@host, or a name from ~/.ssh/config." },
      { key: "name", label: "Name", hint: "Leave it empty to take the address's.", optional: true },
    ],
    run: ({ target, name }) => ({ type: "machine_add", target, ...(name && { name }) }),
  });

const askRename = (v, cx, { no, name }) =>
  v.ask(cx, { title: `Rename ${name}`, submit: "Rename", fields: [{ key: "name", label: "Name", value: name }], run: ({ name }) => ({ type: "machine_rename", no, name }) });

const askPort = (v, cx, { no, name }) =>
  v.ask(cx, {
    title: `Open a page of ${name}`,
    description: "A web server on that machine, in a browser tab here.",
    submit: "Open page",
    fields: [
      { key: "port", label: "Port" },
      { key: "path", label: "Path", hint: "Such as /docs.", optional: true },
    ],
    check: ({ port }) => (/^\d+$/.test(port) && Number(port) >= 1 && Number(port) <= 65535 ? "" : "A port is a number from 1 to 65535."),
    run: ({ port, path }) => ({ type: "machine_open_page", no, port: Number(port), ...(path && { path }) }),
    then: () => v.leave(),
  });

/**
 * The command of what the core offers to do with a machine: its own words for it, or none.
 * @returns {import("deckhand").Command | undefined}
 */
export function machineCommand({ no, action, status }) {
  if (action === "Cancel") return { type: "machine_install", no, cancel: true };
  if (["Install…", "Update", "Retry"].includes(action)) return { type: "machine_install", no };
  if (action === "Log in…") return { type: "machine_login", no };
  if (action === "Keep running…") return { type: "machine_linger", no };
  if (action || status === "online") return { type: "machine_connect", no };
}

function machineRow(v, machine) {
  const id = `machine-${machine.no}`;
  const { no, name, status, action } = machine;
  const next = machineCommand(machine);
  const reconnects = next && next.type !== "machine_connect" && status !== "connecting";
  const quiet = /** @type {const} */ ({ variant: "ghost" });
  return [
    row(id, name, facts(machine.target, machine.version && `Deckhand ${machine.version}`, machine.os, machine.arch, machine.why), pill([MACHINE_TONE[status] ?? "neutral", machine.label || titled(status)])),
    wide(
      line(
        next && button(`${id}-next`, action || "Reconnect", (cx) => v.do(cx, next, () => next.type === "machine_login" && v.leave())),
        reconnects && button(`${id}-connect`, status === "online" ? "Reconnect" : "Connect", (cx) => v.do(cx, { type: "machine_connect", no }), quiet),
        button(`${id}-page`, "Open page…", (cx) => askPort(v, cx, machine), { ...quiet, disabled: status !== "online" }),
        button(`${id}-rename`, "Rename…", (cx) => askRename(v, cx, machine), quiet),
        button(`${id}-remove`, "Remove…", (cx) => v.do(cx, { type: "machine_remove", no }), quiet),
      ),
      machine.raw && note(machine.raw),
    ),
  ];
}

function machines(v) {
  const { enabled, items = [] } = v.s.machines ?? {};
  const off = enabled === false;
  return [
    group("Other computers", "Work on another computer, from here.", setting(v, "remote_machines"), setting(v, "machines_reachable")),
    group(
      "Machines",
      "",
      off && spot("machines", said(`Machines are off, so Deckhand connects to none of them.${items.length > 0 ? ` ${plural(items.length, "machine")} stay${items.length === 1 ? "s" : ""} on the list, and ${items.length === 1 ? "comes" : "come"} back when you turn machines on above.` : " Turn them on above to add one."}`)),
      off && items.map(({ no, name, target }) => row(`machine-${no}`, name, target, pill(["neutral", "Off"]))),
      !off && items.length === 0 && spot("machines", said("No machines yet.")),
      !off && items.map((machine, i) => (i === 0 ? machineRow(v, machine).map((one, at) => (at === 0 ? spot("machines", one) : one)) : machineRow(v, machine))),
      row("machine_add", "Another machine", off ? "Turn machines on first." : "", button("machine-add", "Add machine…", (cx) => askMachine(v, cx), { disabled: off })),
    ),
  ];
}

export const web = (v) => [parts("web-kinds", TABS.web, v.tab, (tab, cx) => v.turn(cx, { tab })), [browser, machines][v.tab](v)];
