// One mod: what it is, what it may do, what waits for the user, what it adds, and what can be done.

import { Badge, Button, Card, IconButton, KeyValueRow, Row, ScrollArea, Section, Stack, StatusPill, Text } from "deckhand-ui";
import { ModSlot } from "deckhand";
import { ago, plural } from "../../lib/words.js";
import { machineOf } from "../overlays/model.js";
import { STRIKES, addsOf, badCommand, capability, commandLine, groupOf, isCandidate, isEmpty, isHeld, isReviewable, nameOf, opensOf, runs, shortHash, statusOf, whyNoShell } from "./model.js";

/** @typedef {import("./main.js").default} View */
/** @typedef {import("./model.js").Mod} Mod */
/** @typedef {import("./model.js").Adds} Adds */
/** @typedef {import("./model.js").Pane} Pane */

const note = (text) => Text.new(text).size("sm").ink("muted").wrap();
const card = (...lines) => Card.new().children(lines.filter(Boolean));

/** @param {View} view @param {Mod} mod */
export function detail(view, mod) {
  const power = view.power();
  const adds = addsOf(mod);
  const far = view.machineName(mod.plugin);
  return ScrollArea.new(`mods-detail-${mod.plugin}`).child(
    Stack.new()
      .spacing("lg")
      .inset("lg")
      .child(heading(view, mod, power, far))
      .when(!!mod.description, (el) => el.child(Text.new(mod.description).wrap()))
      .children([state(mod, power), ...waiting(mod, far, power)].filter(Boolean))
      .child(overview(view, mod))
      .child(capabilities("What it may do", far, mod.capabilities, mod.approved ? "It asks for nothing." : "Nothing: no version of it is approved."))
      .children(!mod.approved ? [] : adds ? added(view, mod, adds, runs(mod, power)) : [Section.new("What it adds").child(note("Deckhand did not say."))]),
  );
}

// ---- the mod ----

/** @param {View} view @param {Mod} mod */
function heading(view, mod, power, far) {
  const { plugin } = mod;
  const name = nameOf(mod);
  /** A button for a command: it waits for its answer, and for the connection. */
  const button = (id, label, key, press) => {
    const { off, click } = view.guard(key === "review" ? "review_mod" : `plugin.${key}`, mod, press);
    return Button.new(id).label(label).disabled(off).loading(view.busy.has(`${key}:${plugin}`)).on_click(click);
  };
  const first = !mod.approved;
  const held = isHeld(mod);
  const opens = runs(mod, power) && opensOf(mod);
  const disable = /** @type {const} */ ({ type: "plugin.disable", which: { plugin } });
  const bar = [
    // It opens Deckhand's own prompt, and only the answer there approves.
    isReviewable(mod) && button("mod-review", held ? "Review & enable…" : "Review in Deckhand…", "review", () => view.review(mod)).variant("primary"),
    opens && button("mod-open", "Open", "open", () => view.open(mod)).icon("external-link").variant("primary").tooltip(opens),
    // (another machine reads its folder itself)
    !machineOf(plugin) && button("mod-reload", "Reload", "reload", () => view.act(`reload:${plugin}`, { type: "plugin.reload", which: { plugin } })).icon("rotate-cw").tooltip("Load it from its folder again. It stays off when it is off."),
    ...(mod.can_revert ? [false, true] : []).map((restore_data) => {
      const label = restore_data ? "Revert with its data" : "Revert";
      const data = restore_data ? "What it stored goes back to how it was then, too: what came since is lost." : "What it stored stays as it is.";
      return button(restore_data ? "mod-revert-data" : "mod-revert", label, "revert", () =>
        view.ask({ mod, key: "revert", verb: label, title: `Revert ${name}${restore_data ? " with its data" : ""}?`, message: `The version before this one takes its place, and the mod is turned off. ${data} To run it again needs your approval in Deckhand's own prompt.`, request: { type: "plugin.revert", plugin, restore_data } }),
      );
    }),
    first && !held && button("mod-reject", "Reject", "disable", () => view.ask({ mod, key: "disable", verb: "Reject", title: `Reject ${name}?`, message: "It does not run, and Deckhand does not ask about it again. Its files stay where they are.", request: disable })),
    !first && !held &&
      button("mod-disable", "Disable", "disable", () =>
        view.ask({ mod, key: "disable", verb: "Disable", title: `Disable ${name}?`, message: "It stops at once, with its panes, actions and commands. To turn it on again is an approval, which this page cannot give.", request: disable }),
      ),
  ];
  return Row.new()
    .align("start")
    .justify("between")
    .spacing("md")
    .flex_wrap()
    .child(
      Stack.new()
        .spacing("xs")
        .min_w_0()
        .child(Text.new(name).size("lg").weight("semibold").wrap())
        .child(Row.new().spacing("sm").flex_wrap().child(StatusPill.new(...statusOf(mod, power))).child(note([mod.version && `v${mod.version}`, mod.by_agent ? "Made by an agent" : "Made by you", far && `On ${far}`].filter(Boolean).join(" · ")))),
    )
    .child(Row.new().spacing("xs").flex_wrap().children(bar.filter(Boolean)));
}

/** Why it does not run as it is, when that takes a word. @param {Mod} mod */
function state(mod, power) {
  if (mod.archived) return null;
  if (mod.state === "quarantined") {
    return card(
      Row.new().child(StatusPill.new("danger", "Quarantined")),
      Text.new(`It failed ${STRIKES} times in a row, so Deckhand turned it off: its worker is stopped and its access is taken back.`).wrap(),
      mod.last_error && Text.new(mod.last_error).ink("danger").mono().wrap(),
      note("There is no reset. Reload reads its files again but keeps it off: running it again is an approval, which only Deckhand itself can ask you for: Review & enable opens its prompt."),
    );
  }
  if (mod.state === "disabled") {
    return card(
      Row.new().child(StatusPill.new("neutral", "Turned off")),
      Text.new("You turned it off, or rejected or reverted it. It stays off through reloads and restarts.").wrap(),
      note("Turning it on is an approval: only Deckhand itself can ask you for one, never a panel. Review & enable opens its prompt."),
    );
  }
  if (mod.state === "changed") return card(Row.new().child(StatusPill.new("danger", "Changed on disk")), Text.new(runs(mod, power) ? "Its files are not the ones you approved. What runs is Deckhand's own copy of those. Reload to have the new version reviewed." : "Its files are not the ones you approved. Reload to have the new version reviewed.").wrap());
  if (mod.state === "broken") return card(Row.new().child(StatusPill.new("danger", "It could not be loaded")), Text.new(mod.last_error || "Its folder is gone or its plugin.toml is wrong.").ink("danger").wrap());
  return null;
}

/** A version the user has not approved: what it asks for, and where to answer. @param {Mod} mod */
function waiting(mod, far, power) {
  if (!isCandidate(mod) || mod.archived) return [];
  const held = isHeld(mod);
  const adds = mod.would_add;
  return [
    Section.new("Waiting for your approval")
      .child(
        card(
          Row.new().spacing("sm").child(StatusPill.new("warning", mod.approved ? "A new version" : "Never approved")).child(note(shortHash(mod.package))),
          Text.new(
            held
              ? "The mod is off, so Deckhand does not ask about this version."
              : "Deckhand asks about it in its own prompt, over the window, with the exact version and what it may do. Only you can answer there: no panel or mod can approve one.",
          ).wrap(),
          runs(mod, power) && note("Until you answer, the version you approved goes on running."),
        ),
      )
      .child(capabilities("It asks for", far, mod.asks_for, mod.asks_for ? "It asks for nothing." : "Deckhand did not say.", (cap) => !!mod.approved && !mod.capabilities.includes(cap)))
      .when(!!adds && !isEmpty(adds), (el) => el.child(card(...plain(adds)))),
  ];
}

/** @param {View} view @param {Mod} mod */
function overview(view, mod) {
  const path = view.folder && !machineOf(mod.plugin) && `${view.folder}/${mod.plugin}`;
  const { used } = mod;
  const last = ago(used?.last / 1000);
  /** @type {[string, string, boolean?][]} */
  const facts = [
    ["Id", mod.plugin, true],
    ["Version", mod.version],
    ["Hash", mod.package, true],
    ["Approved hash", mod.approved === mod.package ? "" : mod.approved || "None", true],
    ["Claims", mod.promise?.claim],
    ["Strikes", `${mod.errors} of ${STRIKES}`],
    // a quarantined one says it above
    ["Last error", groupOf(mod) === "quarantined" || mod.state === "broken" ? "" : mod.last_error],
    ["Used", used?.runs > 0 ? `${plural(used.runs, "time")}${last && `, last ${last === "now" ? "just now" : `${last} ago`}`}` : "Not yet"],
  ];
  return Section.new("Overview").child(
    card(
      ...facts.filter(([, value]) => value).map(([name, value, mono]) => KeyValueRow.new(name, value).mono(!!mono)),
      path && Row.new().spacing("sm").child(Stack.new().flex_1().min_w_0().child(KeyValueRow.new("Folder", path).mono())).child(IconButton.new("mod-copy-path", "copy", "Copy its path").size("sm").on_click((_, cx) => view.copyPath(cx, path))),
    ),
  );
}

/** @param {import("./model.js").Capability[]} [caps] */
function capabilities(title, far, caps = [], none = "", isNew = (_) => false) {
  return Section.new(title).child(
    caps.length > 0
      ? card(
          ...caps.map((cap) => {
            const [text, warns] = capability(cap, far);
            return Row.new()
              .spacing("sm")
              .child(Badge.new(cap).tone(warns ? "warning" : "neutral"))
              .child(Text.new(text).ink(warns ? "warning" : "primary").wrap().flex_1().min_w_0())
              .when(isNew(cap), (el) => el.child(StatusPill.new("info", "New")));
          }),
        )
      : note(none),
  );
}

// ---- what it adds ----

const linkText = ({ action, pane }) => (action ? `Runs its action ${action}` : `Opens its pane ${pane}`);

/** A replacement is never a pane to open on the Mods page. @param {Adds} adds */
const looks = (adds) => [
  ...(adds.themes ?? []).map(({ title }) => KeyValueRow.new("Theme", title)),
  ...(adds.layouts ?? []).map(({ title }) => KeyValueRow.new("Layout", title)),
  ...(adds.panel_overrides ?? []).map(({ panel, title }) => Text.new(`Override ${panel}: ${title}`).ink("warning").wrap()),
];

/** In words alone: what a version that does not run would add. @param {Adds} adds */
const plain = (adds) => [
  Text.new("It would add").weight("medium"),
  ...looks(adds),
  ...adds.actions.map((one) => KeyValueRow.new("Action", one.title || one.id)),
  ...adds.panes.map((one) => KeyValueRow.new("Pane", one.kind === "terminal" ? `${one.title}: ${commandLine(one) || badCommand(one)}` : one.title)),
  ...adds.link_handlers.map((one) => KeyValueRow.new("Links", one.pattern).mono()),
  ...adds.events.map(({ event }) => KeyValueRow.new("Event", event).mono()),
  ...adds.services.map(({ name }) => KeyValueRow.new("Service", name)),
];

/** @param {View} view @param {Mod} mod @param {Adds} adds @param {boolean} on */
function added(view, mod, adds, on) {
  if (isEmpty(adds)) return [Section.new("What it adds").child(note("Nothing that its plugin.toml or its worker names."))];
  const why = !on ? "The mod does not run" : view.offline.value ? "Deckhand is not connected" : "";
  const run = (id, title) => {
    const { off, click } = view.guard("plugin.action", mod, () => view.runAction(mod, { id, label: title }));
    return Button.new(`action-${id}`).label("Run").icon("play").size("sm").disabled(!!why || off).tooltip(why || "Run it as the mod").loading(view.busy.has(`run:${mod.plugin}:${id}`)).on_click(click);
  };
  const group = (title, list, draw) => (list.length > 0 ? [Section.new(title).count(list.length).children(list.map(draw))] : []);
  return [
    ...group("Actions", adds.actions, ({ id, title, subtitle, shortcut }) =>
      Row.new()
        .spacing("sm")
        .child(
          Stack.new()
            .spacing("xxs")
            .flex_1()
            .min_w_0()
            .child(Text.new(title || id))
            .child(note([subtitle, shortcut].filter(Boolean).join(" · ") || id)),
        )
        .child(run(id, title)),
    ),
    ...group("Choose in Settings → Appearance", looks(adds), (row) => row),
    ...group("Panes", adds.panes, (pane) => (pane.kind === "terminal" ? commandPane(view, mod, pane, why) : ownPane(view, mod, pane))),
    ...group("Links", adds.link_handlers, (one) => card(KeyValueRow.new("Matches", one.pattern).mono(), note(linkText(one)))),
    ...group("Events", adds.events, ({ event }) => Row.new().child(Text.new(event).mono())),
    ...group("Services", adds.services, ({ name, description }) => card(Text.new(name).weight("medium"), description && note(description))),
  ];
}

/** @param {Pane} pane */
const paneTitle = (pane, ...rest) =>
  Row.new()
    .spacing("sm")
    .child(Text.new(pane.title || pane.id).weight("medium").flex_1().min_w_0())
    .when(!!pane.placement, (el) => el.child(Badge.new(pane.placement)))
    .children(rest);

/** The mod's own interface, as it runs now: the window has it only of a mod that runs as it was approved. @param {View} view @param {Mod} mod @param {Pane} pane */
function ownPane(view, mod, pane) {
  const live = runs(mod, view.power()) && view.live.value?.some((one) => one.id === mod.plugin && one.hash === mod.approved);
  return card(paneTitle(pane), live ? Stack.new().h(280).child(ModSlot.new(`mods-${mod.plugin}-${pane.id}`, { mod: mod.plugin, pane: pane.id })) : note("It is shown while the mod runs."));
}

/** @param {View} view @param {Mod} mod @param {Pane} pane @param {string} off */
function commandPane(view, mod, pane, off) {
  const session = view.session.value;
  const why = off || whyNoShell(mod, pane, session);
  const launch = view.guard("shell.open", mod, () => view.launch(mod, pane, session));
  return card(
    paneTitle(pane, Button.new(`launch-${pane.id}`).label("Open in a shell").icon("terminal").size("sm").disabled(!!why || launch.off || !view.allowed.value?.can.includes("terminal.send_text")).tooltip(why || "Types the command into a new shell. Return runs it.").loading(view.busy.has(`launch:${mod.plugin}:${pane.id}`)).on_click(launch.click)),
    Text.new(commandLine(pane) || badCommand(pane)).mono().wrap(),
    pane.folder && KeyValueRow.new("Runs in", pane.folder).mono(),
  );
}
