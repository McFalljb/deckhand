// Overview: how Atlas is set, and everything that waits for the user's word.

import { div } from "gpui-kit";
import { Badge, Card, Divider, EmptyState, Kbd, Row, ScrollArea, Section, Stack, StatusPill, Text } from "deckhand-ui";
import { store, watch } from "deckhand";
import { ask } from "./ask.js";
import { facts, line, note, plural, press, sentence } from "./words.js";

/** What waits, each kind by itself. Only what is drawn is counted: a native skill, or a mod that was turned off, waits for nobody. */
export function waiting(atlas, settings, ignored = {}) {
  const mine = (settings.skills ?? []).filter((one) => one.source === "deckhand" && one.status !== "archived");
  const found = {
    proposals: (atlas.inbox?.items ?? []).filter((one) => !one.retired && one.kind === "customization"),
    drafts: mine.filter((one) => one.status === "draft"),
    files: mine.filter((one) => one.trusted === false && ignored[one.name] !== one.version),
    mods: (atlas.mods?.items ?? []).filter((one) => !one.archived && one.hold !== "disabled" && one.waiting_approval),
    overlays: (settings.harness_overlays ?? []).filter((one) => one.status === "pending"),
  };
  const known = atlas.inbox?.items ? found.proposals.length : atlas.status?.pending_proposals || atlas.pending || 0;
  return { ...found, count: known + found.drafts.length + found.files.length + found.mods.length + found.overlays.length };
}

export class Inbox {
  constructor(atlas, cx) {
    this.atlas = atlas;
    this.state = watch((s) => s.atlas);
    this.settings = watch((s) => s.settings);
    this.keys = cx.focus_handle();
    this.open = ""; // the proposal that is read
    this.inspected = ""; // the skill whose files are
    this.ignored = {}; // name: version, until Atlas is closed
  }

  shown() {}

  hidden() {
    Object.assign(this, { inspected: "", ignored: {} });
  }

  waiting() {
    return waiting(this.state.value, this.settings.value, this.ignored);
  }

  /** The keys of the proposal that is read: a, d and x. They are the page's only while it has the keyboard. */
  key(event, cx) {
    // what waits is asked of the store: a second press can come before the next draw
    const one = waiting(store.getState().atlas, store.getState().settings).proposals.find(({ id }) => id === this.open);
    const answer = one && { a: "approve", d: "dismiss", x: "later" }[event.keystroke];
    if (!answer) return;
    cx.stop_propagation();
    this.answer(cx, one, answer);
  }

  /** @param {"approve" | "dismiss" | "later"} answer */
  answer(cx, { id }, answer) {
    if (this.answering === id) return;
    this.answering = id;
    const free = () => void (this.answering = "");
    const request = answer === "approve" ? { type: "proposal_approve", id } : { type: "proposal_dismiss", id, ...(answer === "dismiss" && { remember: true }) };
    ask(cx, /** @type {import("deckhand").Command} */ (request), free, (why) => (free(), this.atlas.refused(why)));
  }

  render() {
    const atlas = this.state.value;
    const found = this.waiting();
    const undo = atlas.undo?.change_id;
    const page = div().size_full().track_focus(this.keys);
    page.on_key_down((event, cx) => this.key(event, cx));
    return page.child(
      ScrollArea.new("atlas-inbox").child(
        Stack.new()
          .inset("lg")
          .spacing("lg")
          .max_w(860)
          .when(undo, (el) =>
            el.child(
              Card.new().child(
                Row.new()
                  .justify("between")
                  .child(Text.new("Your last approval can be taken back."))
                  .child(press("inbox-undo", "Undo last approval", (cx) => ask(cx, { type: "ledger_undo", change_id: undo })).icon("undo-2")),
              ),
            ),
          )
          .when(atlas.inbox?.error, (el) => el.child(line(`The proposals could not be read: ${atlas.inbox.error}`, "danger")))
          .when(found.count === 0 && !atlas.inbox?.error, (el) => el.child(EmptyState.new("Nothing waits for you").icon("circle-check").description("What Atlas and your agents want to change comes here first.")))
          .children(this.groups(found)),
      ),
    );
  }

  groups({ proposals, drafts, files, mods, overlays }) {
    const group = (title, list, draw) => (list.length > 0 ? [Section.new(title).count(list.length).children(list.map(draw))] : []);
    return [
      ...group("Proposals", proposals, (one) => this.proposal(one)),
      ...group("Draft skills", drafts, ({ name, version, description }) =>
        this.review(name, description, [
          press(`draft-use-${name}`, "Activate", (cx) => ask(cx, { type: "skill_graduate", name, expected_version: version })).variant("primary"),
          press(`draft-archive-${name}`, "Archive", (cx) => ask(cx, { type: "skill_write", op: "archive", name, expected_version: version })),
          this.link(`draft-link-${name}`, "Open in Skills", "settings:skills"),
        ]),
      ),
      ...group("Skill files", files, (one) => this.files(one)),
      ...group("Mods", mods, ({ id, name, pending_caps: caps = [] }) =>
        this.review(name || id, `${id} · Asks for: ${caps.join(", ") || "nothing"}${caps.includes("exec") ? " · Can run any command on this Mac" : ""}`, [
          press(`mod-off-${id}`, "Reject and turn off", (cx) => ask(cx, { type: "mod_disable", id })),
          this.link(`mod-link-${id}`, "Open in Mods", "settings_mods"),
          // only the window's own prompt may approve one
          note("Approve it in the prompt Deckhand shows for it."),
        ]),
      ),
      ...group("Harness install rules", overlays, ({ id, harness, row_id: row, content }) =>
        this.review(
          `${harness} · ${row}`,
          [content?.min_version && `Minimum version: ${content.min_version}`, content?.install_cmd && `Install: ${content.install_cmd}`, content?.update_cmd && `Update: ${content.update_cmd}`].filter(Boolean).join("\n"),
          [
            press(`rule-use-${id}`, "Approve", (cx) => ask(cx, { type: "harness_overlay_approve", overlay_id: id })).variant("primary"),
            press(`rule-remove-${id}`, "Remove", (cx) => ask(cx, { type: "harness_overlay_remove", overlay_id: id })),
            this.link(`rule-link-${id}`, "Open in Harnesses", "settings:overlays"),
          ],
        ),
      ),
    ];
  }

  link(id, label, widget) {
    return press(id, label, () => this.atlas.leave({ type: "set_focus", widget })).variant("ghost");
  }

  review(title, detail, actions) {
    return Card.new()
      .child(Text.new(title).weight("medium").wrap())
      .when(detail, (el) => el.child(line(detail)))
      .child(Row.new().spacing("sm").flex_wrap().children(actions));
  }

  proposal(one) {
    const { id } = one;
    const open = this.open === id;
    const answer = (kind) => (cx) => this.answer(cx, one, kind);
    const read = (cx) => {
      this.open = open ? "" : id;
      this.keys.focus();
      cx.notify();
    };
    return Card.new()
      .child(
        Row.new()
          .spacing("sm")
          .child(Badge.new(one.provenance || "atlas"))
          .child(Text.new([one.scope || "Every project", one.target || "Customization"].join(" · ")).size("sm").ink("muted").flex_1().min_w_0()),
      )
      .child(Text.new(one.summary || id).weight("medium").wrap())
      .when(open, (el) =>
        el
          .when(one.why, (el) => el.child(line(one.why)))
          .when(one.seen_sessions > 1, (el) => el.child(note(`Seen in ${one.seen_sessions} sessions`)))
          .child(Divider.new())
          .when(one.preview, (el) => el.child(Text.new(one.preview).size("sm").mono().wrap()))
          .when(one.custom, (el) => el.child(line(`Runs ${one.custom}`)))
          .when(one.delivery, (el) => el.child(note(one.delivery)))
          .when(one.similar, (el) => el.child(note(`Like: ${one.similar}`))),
      )
      .when(one.conflict, (el) => el.child(line(one.conflict, "warning")))
      .child(
        Row.new()
          .spacing("sm")
          .flex_wrap()
          .child(press(`proposal-read-${id}`, open ? "Hide change" : "Review change", read).icon(open ? "chevron-down" : "chevron-right").variant("ghost"))
          .when(open, (el) => el.child(press(`proposal-approve-${id}`, "Approve", answer("approve")).variant("primary")).child(Kbd.new("a")))
          .child(press(`proposal-dismiss-${id}`, "Dismiss", answer("dismiss")).tooltip("Atlas will not ask for this again"))
          .when(open, (el) => el.child(Kbd.new("d")).child(press(`proposal-later-${id}`, "Not now", answer("later"))).child(Kbd.new("x")))
          .child(this.link(`proposal-link-${id}`, "Safety", "settings:safety")),
      );
  }

  /** The files beside a skill are trusted in two steps, with their place shown in between. */
  files({ name, version, path }) {
    const looked = this.inspected === name;
    const trust = (cx) => {
      this.inspected = looked ? "" : name;
      if (looked) ask(cx, { type: "skill_trust_assets", name });
      cx.notify();
    };
    return this.review(name, looked ? `Check the files beside ${path || "SKILL.md"} first: this trusts all of them as they are now.` : "It has new or changed files that are not trusted.", [
      press(`files-trust-${name}`, looked ? "Trust these files" : "Inspect and trust…", trust).variant(looked ? "primary" : "secondary"),
      press(`files-later-${name}`, "Ignore for now", (cx) => ((this.ignored[name] = version), cx.notify())),
      this.link(`files-link-${name}`, "Open in Skills", "settings:skills"),
    ]);
  }

  /** Beside the inbox: how Atlas is set. */
  rail() {
    const { status = {}, safety = {}, name, session, tab, unread } = this.state.value;
    const on = (yes) => (yes ? "On" : "Off");
    return ScrollArea.new("atlas-status").child(
      Stack.new()
        .inset("lg")
        .spacing("lg")
        .child(
          Section.new(name || "Atlas")
            .child(Row.new().child(tab ? StatusPill.new("success", "Its chat is open") : StatusPill.new("neutral", "Not started")))
            .children(facts([["Model", status.model || "pi default"], ["Waiting for you", String(this.waiting().count)], ["Unread", unread ? plural(unread, "message") : ""]]))
            .when(tab, (el) => el.child(Row.new().child(press("atlas-restart", `Restart ${name || "Atlas"}`, (cx) => ask(cx, { type: "restart_session", session, tab_id: tab })).icon("rotate-cw").size("sm")))),
        )
        .child(
          Section.new("Safety")
            .children(
              facts([
                ["Permissions", sentence(safety.permission_level)],
                ["Mods", sentence(safety.dial_mods)],
                ["Memory", sentence(safety.dial_atlas_memory)],
                ["Skills", sentence(safety.dial_atlas_skills)],
                ["Confirmations", safety.confirm_overrides_count ? plural(safety.confirm_overrides_count, "change") : ""],
                ["Agent memory", on(safety.atlas_learns)],
                ["Mods run", safety.mods_paused ? "Paused" : on(safety.mods_enabled)],
              ]),
            )
            .when(safety.dials_mixed, (el) => el.child(note("Its parts are set one by one.")))
            .child(Row.new().child(this.link("atlas-safety", "Change in Settings", "settings:safety"))),
        ),
    );
  }
}
