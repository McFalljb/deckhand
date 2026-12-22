// Messages between live agent tabs: those that wait, the tabs that can be written to, and what Atlas
// proposes. The core never shows what a message says, only who sent it and how long it is.
//
// `peer_approve`, `peer_drop` and `peer_set_mute` are the user's in src/core/command_table.odin, but
// newer than the released schema `deckhand.d.ts` is made from: hence the casts. The other `peer_*` are
// for the agents alone, so what the user writes goes to a tab as their own prompt.

import { Badge, Button, Card, EmptyState, Icon, IconButton, Row, Stack, StatusPill, Text } from "deckhand-ui";
import { run } from "deckhand";
import { bytesText, harnessIcon, harnessName, noticesOf, statusOf } from "./model.js";
import { muteSwitch } from "./session.js";

export function peersTab(view) {
  const tabs = view.peers.value;
  const peers = tabs.filter((tab) => tab.peer_supported);
  const notices = noticesOf(tabs);
  const inbox = view.inbox.value ?? [];
  if (tabs.length + inbox.length === 0) {
    return EmptyState.new("No live agents").icon("network").description("Agent tabs that can write to each other are listed here, with the messages that wait.").action(Button.new("peers-new").label("New session").on_click(() => run("new_session")));
  }
  return Stack.new()
    .spacing("lg")
    .inset("md")
    .children(notices.length > 0 ? [view.group("held", "Waiting messages", notices.length, notices.map((one) => message(view, peers, one)))] : [])
    .children(peers.length > 0 ? [view.group("peers", "Live agents", peers.length, peers.map((tab) => peer(view, tab)))] : [])
    .children(inbox.length > 0 ? [view.group("inbox", "Atlas's proposals", inbox.length, inbox.map((one) => proposal(view, one)))] : []);
}

const jump = (view, tab, id) => IconButton.new(id, "arrow-right", "Show the tab").size("sm").on_click(() => void view.send({ type: "focus_tab", tab_id: tab }));

/** The command that says something to an agent's tab as the user. */
const prompt = (tab) => (text) => /** @type {const} */ ({ type: tab.kind === "pi" ? "pi_prompt" : "claude_prompt", tab_id: tab.id, text });

const nameOf = (view, tab) => tab.title || view.titles.value?.[tab.session] || harnessName(tab.harness);

/** One that waits: for the user's word, or for its tab to be ready. */
function message(view, peers, { notice, to }) {
  const { mail_id, ask_id, from_tab, from_harness, from_title, awaiting, bytes } = notice;
  const from = peers.find((tab) => tab.id === from_tab);
  const peerCommand = (type) => void view.send(/** @type {any} */ ({ type, mail_id }));
  return Card.new()
    .child(
      Row.new()
        .spacing("sm")
        .child(Icon.new(harnessIcon(from_harness)))
        .child(Text.new(from_title || harnessName(from_harness)).weight("medium").flex_1().min_w_0())
        .child(StatusPill.new(awaiting ? "warning" : "info", awaiting ? "Needs approval" : "Queued")),
    )
    .child(Text.new(`${ask_id ? "Asks" : "Writes to"} ${nameOf(view, to)} · ${bytesText(bytes)}${ask_id ? " · expects a reply" : ""}`).size("sm").ink("muted").wrap())
    .when(awaiting && to.peer_muted, (el) => el.child(Text.new("That tab is muted. Unmute it to approve this.").size("sm").ink("warning").wrap()))
    .child(
      Row.new()
        .spacing("xs")
        .flex_wrap()
        .when(awaiting, (el) => el.child(Button.new(`approve-${mail_id}`).label("Approve").variant("primary").size("sm").disabled(to.peer_muted === true).on_click(() => peerCommand("peer_approve"))))
        .child(Button.new(`drop-${mail_id}`).label("Drop").size("sm").on_click(() => peerCommand("peer_drop")))
        .when(from !== undefined, (el) => el.child(view.composer(`reply-${mail_id}`, "Reply to the sender", prompt(from))))
        .child(jump(view, to.id, `message-tab-${mail_id}`)),
    );
}

function peer(view, tab) {
  const agent = view.peerAgents.value?.find((one) => one.tab === tab.id) ?? {};
  const [tone, status] = statusOf({ ...agent, status: tab.status });
  const session = view.titles.value?.[tab.session] ?? "";
  const about = [harnessName(tab.harness), tab.model, session !== tab.title ? session : ""].filter(Boolean).join(" · ");
  return Card.new()
    .child(Row.new().spacing("sm").child(Icon.new(harnessIcon(tab.harness))).child(Text.new(nameOf(view, tab)).weight("medium").flex_1().min_w_0()).when(tab.peer_muted === true, (el) => el.child(Badge.new("Muted"))).child(StatusPill.new(tone, status)))
    .child(Text.new(about).size("sm").ink("muted"))
    .child(Row.new().spacing("xs").flex_wrap().child(view.composer(`peer-${tab.id}`, "Message", prompt(tab))).child(jump(view, tab.id, `peer-tab-${tab.id}`)).child(muteSwitch(view, tab.id, tab.peer_muted === true)));
}

/** What Atlas would change. All of it is read, and approved, on Atlas's own page. */
function proposal(view, { id, summary, why, target }) {
  return Card.new()
    .child(Text.new(summary || "Proposal").weight("medium").wrap())
    .child(Text.new([why, target].filter(Boolean).join(" · ")).size("sm").ink("muted").wrap())
    .child(
      Row.new()
        .spacing("xs")
        .child(Button.new(`proposal-review-${id}`).label("Review in Atlas").size("sm").on_click(() => run("atlas_tab_inbox")))
        .child(Button.new(`proposal-dismiss-${id}`).label("Dismiss").size("sm").variant("ghost").on_click(() => void view.send({ type: "proposal_dismiss", id }))),
    );
}
