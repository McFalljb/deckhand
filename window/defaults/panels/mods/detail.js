// One mod: what it is, what it may do, what waits for the user, what it adds, and what can be done.

import { Badge, Button, Card, IconButton, KeyValueRow, Row, ScrollArea, Section, Stack, StatusPill, Text } from "deckhand-ui";
import { ModSlot } from "deckhand";
import { STRIKES, addsOf, capability, commandLine, groupOf, isEmpty, isHeld, isWaiting, nameOf, runs, shortHash, statusOf } from "./model.js";

const note = (text) => Text.new(text).size("sm").ink("muted").wrap();
const card = (...lines) => Card.new().children(lines.filter(Boolean));
/** Whether Deckhand has something to ask about it: a held mod's approved version, or one that waits (`ModReview::asked_for`, window/src/protected.rs). */
const isReviewable = (mod) => !mod.archived && ((isHeld(mod) && !!mod.approved_hash) || ((isHeld(mod) || isWaiting(mod)) && !!mod.hash && mod.hash !== mod.approved_hash));

export function detail(view, mod) {
  const power = view.power();
  const adds = addsOf(mod, view.adds, view.live.value);
  return ScrollArea.new(`mods-detail-${mod.id}`).child(
    Stack.new()
      .spacing("lg")
      .inset("lg")
      .child(heading(view, mod, power))
      .when(mod.description, (el) => el.child(Text.new(mod.description).wrap()))
      .children([state(mod, power), waiting(mod, adds.next, power)].filter(Boolean))
      .child(overview(view, mod))
      .child(capabilities("What it may do", mod.caps, mod.approved_hash ? "It asks for nothing." : "Nothing: no version of it is approved."))
      .children(adds.now ? added(view, mod, adds.now, runs(mod, power)) : mod.approved_hash ? [Section.new("What it adds").child(note(view.adds ? "Deckhand did not say." : "Reading…"))] : []),
  );
}

// ---- the mod ----

function heading(view, mod, power) {
  const name = nameOf(mod);
  const busy = (type) => view.busy.has(`${type}:${mod.id}`);
  const ask = (type, id, label, asked) => Button.new(id).label(label).loading(busy(type)).on_click(() => view.ask({ mod, verb: label, request: { type, id: mod.id }, ...asked }));
  const opens = mod.open && mod.open !== "details" && runs(mod, power);
  const first = isWaiting(mod) && !mod.approved_hash;
  const bar = [
    // The window's own command, not the core's: it opens Deckhand's prompt, and only the answer there approves.
    // It is taken in the click itself, never after an `await`; `act` sends it before its first.
    isReviewable(mod) &&
      Button.new("mod-review").label(isHeld(mod) ? "Review & enable…" : "Review in Deckhand…").variant("primary").loading(busy("review_mod")).on_click(() => view.act(`review_mod:${mod.id}`, { type: "review_mod", id: mod.id })),
    opens && Button.new("mod-open").label("Open").icon("external-link").variant("primary").tooltip(mod.open_label || "").loading(busy("mod_open")).on_click(() => view.act(`mod_open:${mod.id}`, { type: "mod_open", mod_id: mod.id })),
    Button.new("mod-reload").label("Reload").icon("rotate-cw").tooltip("Load it from its folder again. It stays off when it is off.").loading(busy("mod_reload")).on_click(() => view.act(`mod_reload:${mod.id}`, { type: "mod_reload", id: mod.id }, () => view.read())),
    mod.has_previous &&
      ask("mod_revert", "mod-revert", "Revert", {
        title: `Revert ${name}?`,
        message: "The version before this one takes the place of its files, and the mod is turned off. To run it again needs your approval in Deckhand's own prompt.",
      }),
    first && !isHeld(mod) && ask("mod_disable", "mod-reject", "Reject", { title: `Reject ${name}?`, message: "It does not run, and Deckhand does not ask about it again. Its files stay where they are." }),
    !first && !isHeld(mod) &&
      ask("mod_disable", "mod-disable", "Disable", {
        title: `Disable ${name}?`,
        message: "It stops at once, with its panes, actions and commands. To turn it on again is an approval, which this page cannot give.",
      }),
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
        .child(Row.new().spacing("sm").flex_wrap().child(StatusPill.new(...statusOf(mod, power))).child(note([mod.version && `v${mod.version}`, mod.created_by === "agent" ? "Made by an agent" : mod.created_by && "Made by you"].filter(Boolean).join(" · ")))),
    )
    .child(Row.new().spacing("xs").flex_wrap().children(bar.filter(Boolean)));
}

/** Why it does not run as it is, when that takes a word. */
function state(mod, power) {
  const group = groupOf(mod);
  if (group === "quarantined") {
    return card(
      Row.new().child(StatusPill.new("danger", "Quarantined")),
      Text.new(`It failed ${STRIKES} times in a row, so Deckhand turned it off: its worker is stopped and its access is taken back.`).wrap(),
      mod.last_error && Text.new(mod.last_error).ink("danger").mono().wrap(),
      note("There is no reset. Reload reads its files again but keeps it off: running it again is an approval, which only Deckhand itself can ask you for: Review & enable opens its prompt."),
    );
  }
  if (group === "disabled" && isHeld(mod)) {
    return card(
      Row.new().child(StatusPill.new("neutral", "Turned off")),
      Text.new("You turned it off, or rejected or reverted it. It stays off through reloads and restarts.").wrap(),
      note("Turning it on is an approval: only Deckhand itself can ask you for one, never a panel. Review & enable opens its prompt."),
    );
  }
  if (mod.status === "out_of_band") return card(Row.new().child(StatusPill.new("danger", "Changed on disk")), Text.new(runs(mod, power) ? "Its files are not the ones you approved. The approved worker goes on; its panes are taken out. Reload to have the new version reviewed." : "Its files are not the ones you approved. Reload to have the new version reviewed.").wrap());
  if (mod.status === "error") return card(Row.new().child(StatusPill.new("danger", "It could not be loaded")), Text.new(mod.last_error || "Its folder is gone or its mod.toml is wrong.").ink("danger").wrap());
  return null;
}

/** A version the user has not approved: what it asks for, and where to answer. */
function waiting(mod, adds, power) {
  if (!isWaiting(mod)) return null;
  const has = new Set(mod.caps ?? []);
  return Section.new("Waiting for your approval")
    .child(
      card(
        Row.new().spacing("sm").child(StatusPill.new("warning", mod.approved_hash ? "A new version" : "Never approved")).child(note(shortHash(mod.hash))),
        Text.new(
          isHeld(mod)
            ? "The mod is off, so Deckhand does not ask about this version."
            : "Deckhand asks about it in its own prompt, over the window, with the exact version and what it may do. Only you can answer there: no panel or mod can approve one.",
        ).wrap(),
        runs(mod, power) && note("Until you answer, the version you approved goes on running."),
      ),
    )
    .child(capabilities("It asks for", mod.pending_caps, "It asks for nothing.", (cap) => mod.approved_hash && !has.has(cap)))
    .when(adds && !isEmpty(adds), (el) => el.child(card(...plain(adds))));
}

function overview(view, mod) {
  const path = view.folder && `${view.folder}/${mod.id}`;
  const facts = [
    ["Id", mod.id, true],
    ["Version", mod.version],
    ["Hash", mod.hash, true],
    ["Approved hash", mod.approved_hash === mod.hash ? "" : mod.approved_hash || "None", true],
    ["Claims", mod.claim],
    ["Strikes", `${mod.errors ?? 0} of ${STRIKES}`],
    // a quarantined one says it above
    ["Last error", groupOf(mod) === "quarantined" || mod.status === "error" ? "" : mod.last_error],
    ["Used", mod.use_count > 0 ? `${mod.use_count} ${mod.use_count === 1 ? "time" : "times"}${mod.last_used ? `, last ${mod.last_used === "now" ? "just now" : `${mod.last_used} ago`}` : ""}` : "Not yet"],
  ];
  return Section.new("Overview").child(
    card(
      ...facts.filter(([, value]) => value).map(([name, value, mono]) => KeyValueRow.new(name, value).mono(!!mono)),
      path && Row.new().spacing("sm").child(Stack.new().flex_1().min_w_0().child(KeyValueRow.new("Folder", path).mono())).child(IconButton.new("mod-copy-path", "copy", "Copy its path").size("sm").on_click((_, cx) => view.copyPath(cx, path))),
    ),
  );
}

function capabilities(title, caps, none, isNew = (_) => false) {
  return Section.new(title).child(
    caps?.length > 0
      ? card(
          ...caps.map((cap) => {
            const [text, warns] = capability(cap);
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

/** In words alone: what a version that does not run would add. */
const plain = (adds) => [
  Text.new("It would add").weight("medium"),
  ...adds.actions.map((one) => KeyValueRow.new("Action", one.label || one.id)),
  ...adds.panes.map((one) => KeyValueRow.new("Pane", one.kind === "command" ? `${one.title}: ${commandLine(one)}` : one.title)),
  ...adds.link_handlers.map((one) => KeyValueRow.new("Links", one.pattern).mono()),
  ...adds.events.map((one) => KeyValueRow.new("Event", one).mono()),
];

function added(view, mod, adds, on) {
  if (isEmpty(adds)) return [Section.new("What it adds").child(note("Nothing that its mod.toml or its worker names."))];
  const why = on ? "" : "The mod does not run";
  const group = (title, list, draw) => (list.length > 0 ? [Section.new(title).count(list.length).children(list.map(draw))] : []);
  return [
    ...group("Actions", adds.actions, ({ id, label, description, shortcut }) =>
      Row.new()
        .spacing("sm")
        .child(
          Stack.new()
            .spacing("xxs")
            .flex_1()
            .min_w_0()
            .child(Text.new(label || id))
            .child(note([description, shortcut].filter(Boolean).join(" · ") || id)),
        )
        .child(Button.new(`action-${id}`).label("Run").icon("play").size("sm").disabled(!on).tooltip(why || "Run it as the mod").loading(view.busy.has(`run:${mod.id}:${id}`)).on_click(() => view.runAction(mod, { id, label }))),
    ),
    ...group("Panes", adds.panes, (pane) => (pane.kind === "command" ? commandPane(view, mod, pane, why) : gpuiPane(view, mod, pane))),
    ...group("Links", adds.link_handlers, (one) => card(KeyValueRow.new("Matches", one.pattern).mono(), note(linkText(one)))),
    ...group("Events", adds.events, (one) => Row.new().child(Text.new(one).mono())),
  ];
}

const paneTitle = (pane, ...rest) =>
  Row.new()
    .spacing("sm")
    .child(Text.new(pane.title || pane.id).weight("medium").flex_1().min_w_0())
    .child(Badge.new(pane.placement))
    .children(rest);

/** The mod's own interface, as it runs now: the window has it only of a mod that runs as it was approved. */
function gpuiPane(view, mod, pane) {
  const live = (view.live.value ?? []).some((one) => one.id === mod.id && one.contributes?.panes?.some(({ id }) => id === pane.id));
  return card(paneTitle(pane), live ? Stack.new().h(280).child(ModSlot.new(`mods-${mod.id}-${pane.id}`, { mod: mod.id, pane: pane.id })) : note("It is shown while the mod runs."));
}

function commandPane(view, mod, pane, off) {
  const why = off || (view.session.value ? "" : "Open a session first: its shell opens there");
  return card(
    paneTitle(pane, Button.new(`launch-${pane.id}`).label("Open in a shell").icon("terminal").size("sm").disabled(why !== "").tooltip(why || "Types the command into a new shell. Return runs it.").loading(view.busy.has(`launch:${mod.id}:${pane.id}`)).on_click(() => view.launch(mod, pane))),
    Text.new(commandLine(pane)).mono().wrap(),
    pane.cwd && KeyValueRow.new("Runs in", pane.cwd).mono(),
  );
}
