// Inbox: everything that waits for the user's word, and how Atlas is set.

import { div } from "gpui-kit";
import { Badge, Card, ConfirmModal, Divider, EmptyState, Kbd, OverlayState, Row, ScrollArea, Section, SegmentedControl, Stack, StatusPill, Text } from "deckhand-ui";
import { setUi, store, toast } from "deckhand";
import { harnessName, machineIn, machineOf, online } from "../modals/parts.js";
import { waitsOf } from "./bar.js";
import { clash, facts, line, note, plural, press, sentence, withBack } from "./words.js";

/** @typedef {import("../../lib/protocol.gen.js").ProposalRow} Proposal */
/** @typedef {import("../../lib/protocol.gen.js").SkillRow} Skill */
/** @typedef {Partial<import("./main.js").Read>} Read */
/** @typedef {"approve" | "dismiss" | "later"} Answer */

/** The files beside a skill as they are now: what was looked at, or left for later, was these. @param {Skill} one */
const filesOf = ({ skill, version, files }) => `${skill} ${version} ${files.hash}`;

/** What waits, each kind by itself. A mod that was turned off waits for nobody. @param {Read} v @param {readonly import("../../lib/protocol.gen.js").AgentRuleRow[]} rules */
export function waiting({ atlas, library, plugins }, rules = []) {
  const skills = (library?.skills ?? []).filter((one) => one.status !== "archived");
  return {
    proposals: atlas?.proposals ?? [],
    drafts: skills.filter((one) => one.status === "draft"),
    files: skills.filter(({ files }) => files.count > 0 && !files.trusted),
    mods: Object.values(plugins ?? {}).map(({ about }) => about).filter(({ archived, state }) => !archived && (state === "waiting_for_review" || state === "changed")),
    rules: rules.filter((one) => one.pending),
  };
}

export class Inbox {
  /** @param {import("./main.js").default} atlas */
  constructor(atlas, cx) {
    this.atlas = atlas;
    this.keys = cx.focus_handle();
    this.showDetail = false;
    this.confirm = OverlayState.new("modal");
    /** @type {{ mod: import("../../lib/protocol.gen.js").PluginRow, core?: string } | null} */
    this.reject = null;
    this.open = ""; // the proposal that is read
    /** Where that can count, as it was when it was opened: `[label, scope]`, without a scope as it was proposed. @type {[string, Proposal["scope"]?][]} */
    this.scopes = [];
    this.scope = 0; // which of them
    this.inspected = ""; // the skill whose files are, as they were then
    this.ignored = new Set(); // such files, until Atlas is closed
    this.undo = ""; // the change of the last approval
    this.approvedGen = 0; // monotonic id so an older approval reply never overwrites a newer Undo target
  }

  hidden() {
    this.showDetail = false;
    this.open = "";
    this.select(0);
    this.inspected = "";
    this.ignored.clear();
  }

  read(cx) {
    this.atlas.read(cx, "rules", { type: "agent.rule.list" });
  }

  waiting() {
    return waiting(this.atlas.views, this.atlas.got.rules?.reply?.rules);
  }

  /** The number at the tab: the core's, without what was left for later. */
  count() {
    return Math.max(0, waitsOf(store.getState()) - this.waiting().files.filter((one) => this.ignored.has(filesOf(one))).length);
  }

  /** The keys of the proposal that is read: a, d and x. They are the page's only while it has the keyboard. */
  key(event, cx) {
    // what waits is asked of the store: a second press can come before the next draw
    const one = store.getState().views.atlas?.proposals.find(({ proposal }) => proposal === this.open);
    const answer = one && /** @type {Record<string, Answer>} */ ({ a: "approve", d: "dismiss", x: "later" })[event.keystroke];
    if (!answer) return;
    cx.stop_propagation();
    this.answer(cx, one, answer);
  }

  /** @param {import("gpui-kit").Context} cx @param {Proposal} one @param {Answer} answer */
  answer(cx, { proposal }, answer) {
    const scope = this.scopes[this.scope]?.[1];
    if (answer !== "approve") return this.atlas.send(cx, { type: "proposal.dismiss", proposal, ...(answer === "dismiss" && { remember: true }) }, proposal);
    const approved = ++this.approvedGen;
    this.atlas.send(cx, { type: "proposal.approve", proposal, ...(scope && { scope }) }, proposal, ({ change, warning }) => {
      if (approved === this.approvedGen) this.undo = change ?? "";
      if (warning) toast(warning, "warning");
    });
  }

  /** The window's shortcuts need the same selection. The host looks up the proposal and reviews it itself. */
  select(index) {
    this.scope = index;
    const scope = this.scopes[index]?.[1];
    setUi({ atlas_proposal: this.open ? { proposal: this.open, ...(scope && { scope }) } : null });
  }

  /** Opens a proposal to be read, or closes it. @param {import("gpui-kit").Context} cx @param {Proposal} one */
  review(cx, { proposal, scope }) {
    this.open = this.open === proposal ? "" : proposal;
    const { desk, projects, sessions } = store.getState().views;
    const project = (desk?.session && sessions?.[desk.session]?.project) || desk?.project;
    const { projects: only = [], ...rest } = "all" in scope ? {} : scope;
    this.scopes = [["As proposed"]];
    // (the harnesses and models it was proposed for stay)
    if (only.length > 0) this.scopes.push(["Every project", Object.keys(rest).length > 0 ? rest : { all: true }]);
    if (projects?.[project] && !(only.length === 1 && only[0] === project)) this.scopes.push([`Only ${projects[project].name}`, { ...rest, projects: [project] }]);
    this.select(0);
    this.keys.focus();
    cx.notify();
  }

  // ---- drawing ----

  busy() {
    return this.confirm.is_open();
  }

  overlays() {
    const { reject } = this;
    if (!reject) return [];
    const { plugin: id, name } = reject.mod;
    const target = name && name !== id ? `${name} (${id})` : id;
    return [
      ConfirmModal.new(this.confirm, "Reject and turn off this mod?", `${target} will be disabled, including its panes, actions and commands. Its files stay in place. Turning it on again requires your approval in Deckhand.`)
        .confirm_label("Reject and turn off")
        .danger()
        .on_confirm((cx) => {
          if (this.reject !== reject) return;
          const { views } = store.getState();
          const current = this.waiting().mods.find((one) => one.plugin === id);
          if (!current || current.package !== reject.mod.package || current.approved !== reject.mod.approved || current.state !== reject.mod.state) return toast("The mod changed. Review it again.", "warning");
          if (machineOf(id) && (!views.settings?.machines_on || !online(views, id) || machineIn(views, id)?.core !== reject.core)) return;
          this.atlas.send(cx, { type: "plugin.disable", which: { plugin: id } }, `mod-off-${id}`, ({ warnings }) => warnings.length > 0 && toast(warnings.join(" "), "warning"));
        })
        .on_close((_, cx) => {
          this.reject = null;
          this.atlas.settled(cx);
        }),
    ];
  }

  render() {
    if (this.atlas.compact && this.showDetail) return withBack("inbox", "Back to inbox", this, this.rail());
    const { atlas, library, plugins } = this.atlas.views;
    const { rules } = this.atlas.got;
    const found = this.waiting();
    const undo = atlas?.last_change === this.undo && this.undo;
    const problems = [atlas?.proposals_problem && `Couldn’t load proposals: ${atlas.proposals_problem}`, rules?.problem && `The setup rules could not be read: ${rules.problem}`].filter(Boolean);
    const unread = [!atlas && "proposals", (!library || library.refreshing) && "skills", !plugins && "plugins", !rules?.reply && !rules?.problem && "setup rules"].filter(Boolean);
    const groups = this.groups(found);
    const page = div().size_full().track_focus(this.keys);
    page.on_key_down((event, cx) => this.key(event, cx));
    return page.child(
      ScrollArea.new("atlas-inbox").child(
        Stack.new()
          .inset("lg", this.atlas.compact ? "xs" : "lg")
          .spacing(this.atlas.compact ? "sm" : "lg")
          .max_w(860)
          .when(this.atlas.compact || undo, (el) => {
            const actions = Row.new().spacing("sm").flex_wrap().justify("between")
              .child(this.atlas.compact
                ? press("inbox-status", "Status and safety", (cx) => ((this.showDetail = true), cx.notify())).icon("chevron-right").variant("ghost")
                : line("Your last approval can be taken back."))
              .when(undo, (row) => row.child(this.atlas.act("inbox-undo", "Undo last approval", { type: "ledger.undo", what: { kind: "change", change: /** @type {import("../../lib/protocol.gen.js").ChangeId} */ (undo) } }, clash).icon("undo-2")));
            return el.child(this.atlas.compact ? actions : Card.new().child(actions));
          })
          .children(problems.map((text) => line(text, "danger")))
          .when(unread.length > 0, (el) => el.child(note(`Not read yet: ${unread.join(", ")}.`)))
          .when(groups.length + problems.length + unread.length === 0, (el) => el.child(EmptyState.new("No pending reviews").icon("circle-check").description("Changes that need your approval appear here.")))
          .children(groups),
      ),
    );
  }

  /** @param {ReturnType<typeof waiting>} found */
  groups({ proposals, drafts, files, mods, rules }) {
    const { atlas } = this;
    const group = (title, list, draw) => (list.length > 0 ? [Section.new(title).count(list.length).children(list.map(draw))] : []);
    return [
      ...group("Proposals", proposals, (one) => this.proposal(one)),
      ...group("Draft skills", drafts, ({ skill: name, version, description }) =>
        this.card(name, description, [
          atlas.act(`draft-use-${name}`, "Activate", { type: "skill.graduate", skill: name, version }, undefined, `draft-${name}`).variant("primary"),
          atlas.act(`draft-archive-${name}`, "Archive", { type: "skill.write", op: "archive", skill: name, version }, undefined, `draft-${name}`),
          this.link(`draft-link-${name}`, "Open in Skills", "settings:skills"),
        ]),
      ),
      ...group("Skill files", files.filter((one) => !this.ignored.has(filesOf(one))), (one) => this.files(one)),
      ...group("Mods", mods, (mod) => {
        const { plugin: id, name, asks_for: caps = [] } = mod;
        const { views } = store.getState();
        const core = machineIn(views, id)?.core;
        return this.card(name || id, `${id} · Asks for: ${caps.map(sentence).join(", ") || "nothing"}${caps.includes("exec") ? " · Can run any command on this Mac" : ""}`, [
          press(`mod-off-${id}`, "Reject and turn off…", (cx) => {
            this.reject = { mod, core };
            this.confirm.open();
            cx.notify();
          }).disabled(atlas.sending.has(`mod-off-${id}`) || !atlas.can("plugin.disable") || !online(views, id) || (!!machineOf(id) && !views.settings?.machines_on)),
          this.link(`mod-link-${id}`, "Mods in Settings", "settings_mods"),
          // only the window's own prompt may approve one
          note("Approve it in the prompt Deckhand shows for it."),
        ]);
      }),
      ...group("Harness install rules", rules, ({ rule: id, harness, row, min_version: least, runs_install, runs_update, install = runs_install, update = runs_update, status, why }) =>
        this.card(
          `${harnessName(store.getState().views, harness)} · ${row}`,
          [least && `Minimum version: ${least}`, install && `Install: ${install}`, update && `Update: ${update}`, ...status.map(({ pattern, means }) => `“${pattern}” means ${means}`), why].filter(Boolean).join("\n"),
          [
            atlas.act(`rule-use-${id}`, "Approve", { type: "agent.rule.approve", rule: id }, (_, cx) => this.read(cx), id).variant("primary"),
            atlas.act(`rule-remove-${id}`, "Remove", { type: "agent.rule.reject", rule: id }, (_, cx) => this.read(cx), id),
            this.link(`rule-link-${id}`, "Open in Harnesses", "settings:overlays"),
          ],
        ),
      ),
    ];
  }

  link(id, label, widget) {
    return press(id, label, () => this.atlas.leave({ type: "view.focus", widget })).variant("ghost").disabled(!this.atlas.can("view.focus"));
  }

  card(title, detail, actions) {
    return Card.new()
      .child(Text.new(title).weight("medium").wrap())
      .when(detail, (el) => el.child(line(detail)))
      .child(Row.new().spacing("sm").flex_wrap().children(actions));
  }

  /** Who proposed it. @param {Proposal} one */
  from({ plugin, agent }) {
    const { atlas, agents, plugins } = store.getState().views;
    if (plugin) return plugins?.[plugin]?.about.name || plugin;
    return agent && agent === atlas?.agent ? atlas.name : agents?.[agent]?.title || "An agent";
  }

  /** Where it would count. @param {Proposal["scope"]} scope */
  where(scope) {
    if ("all" in scope) return "Every project";
    const { views } = store.getState();
    return [...(scope.projects ?? []).map((id) => views.projects?.[id]?.name ?? id), ...(scope.harnesses ?? []).map((id) => harnessName(views, id)), ...(scope.models ?? [])].join(", ");
  }

  /** @param {Proposal} one */
  proposal(one) {
    const { proposal: id, sessions, similar_to: like } = one;
    const open = this.open === id;
    const keyed = (button, key) => open ? Row.new().spacing("xs").child(button).child(Kbd.new(key)) : button;
    const off = this.atlas.sending.has(id) || !this.atlas.can("proposal.dismiss");
    return Card.new()
      .child(
        Row.new()
          .spacing("sm")
          .child(Badge.new(this.from(one)))
          .child(Text.new([this.where(one.scope), one.target || sentence(one.kind)].join(" · ")).size("sm").ink("muted").wrap().flex_1().min_w_0()),
      )
      .child(Text.new(one.summary || id).weight("medium").wrap())
      .when(open, (el) =>
        el
          .when(one.why, (el) => el.child(line(one.why)))
          .when(sessions > 1, (el) => el.child(note(`Seen in ${sessions} sessions`)))
          .child(Divider.new())
          .when(one.preview, (el) => el.child(Text.new(one.preview).size("sm").mono().wrap()))
          .when(one.command, (el) => el.child(line(`Runs ${one.command}`)))
          .when(like, (el) => el.child(note(`Like: ${this.atlas.views.atlas.proposals.find((other) => other.proposal === like)?.summary ?? like}`)))
          .when(this.scopes.length > 1, (el) => el.child(SegmentedControl.new(`proposal-scope-${id}`, this.scopes.map(([label]) => label)).index(this.scope).on_select((scope, cx) => (this.select(scope), cx.notify())))),
      )
      .children([one.conflict, one.room, one.locked && "It is locked: nobody changes it before you unlock it."].filter(Boolean).map((text) => line(text, "warning")))
      .child(
        Row.new()
          .spacing("sm")
          .flex_wrap()
          .child(press(`proposal-read-${id}`, open ? "Hide change" : "Review change", (cx) => this.review(cx, one)).icon(open ? "chevron-down" : "chevron-right").variant("ghost"))
          .when(open, (el) => el.child(keyed(press(`proposal-approve-${id}`, "Approve", (cx) => this.answer(cx, one, "approve")).variant("primary").disabled(this.atlas.sending.has(id) || !this.atlas.can("proposal.approve")), "a")))
          .child(keyed(press(`proposal-dismiss-${id}`, "Dismiss", (cx) => this.answer(cx, one, "dismiss")).tooltip("Atlas will not ask for this again").disabled(off), "d"))
          .when(open, (el) => el.child(keyed(press(`proposal-later-${id}`, "Not now", (cx) => this.answer(cx, one, "later")).disabled(off), "x")))
          .child(this.link(`proposal-link-${id}`, "Safety", "settings:safety")),
      );
  }

  /** The files beside a skill are trusted in two steps, with their place shown in between: those that were shown, and no later ones. @param {Skill} one */
  files(one) {
    const { skill: name, path, files } = one;
    const looked = this.inspected === filesOf(one);
    const inspect = (cx) => ((this.inspected = filesOf(one)), cx.notify());
    const trusted = ({ failed }) => failed.length > 0 && toast(failed.map(({ why }) => why).join(" "), "danger");
    return this.card(name, looked ? `Check the files beside ${path || "SKILL.md"} first: this trusts all of them as they are now.` : "It has new or changed files that are not trusted.", [
      looked ? this.atlas.act(`files-trust-${name}`, "Trust these files", { type: "skill.trust", which: { skill: name }, files: files.hash }, trusted).variant("primary") : press(`files-trust-${name}`, "Inspect and trust…", inspect).variant("secondary"),
      press(`files-later-${name}`, "Ignore for now", (cx) => (this.ignored.add(filesOf(one)), cx.notify())),
      this.link(`files-link-${name}`, "Open in Skills", "settings:skills"),
    ]);
  }

  /** Beside the inbox: how Atlas is set. */
  rail() {
    const { atlas, settings } = this.atlas.views;
    const { name = "Atlas", agent, tab, unread } = atlas ?? {};
    const on = (yes) => (yes ? "On" : "Off");
    const { policy } = settings ?? {};
    return ScrollArea.new("atlas-status").child(
      Stack.new()
        .inset("lg")
        .spacing("lg")
        .child(
          Section.new(name)
            .child(Row.new().child(!atlas ? StatusPill.new("neutral", "Not read yet") : tab ? StatusPill.new("success", "Its chat is open") : StatusPill.new("neutral", "Not started")))
            .children(atlas ? facts([["Model", atlas.model || "pi default"], ["Waiting for you", String(this.count())], ["Unread", unread ? plural(unread, "message") : ""]]) : [])
            .when(atlas, (el) =>
              el.child(
                Row.new()
                  .spacing("sm")
                  .flex_wrap()
                  .child((agent ? this.atlas.act("atlas-restart", `Restart ${name}`, { type: "agent.restart", which: { kind: "one", agent } }).icon("rotate-cw") : this.atlas.act("atlas-start", `Start ${name}`, { type: "atlas.start" }).icon("play")).size("sm"))
                  .when(agent, (el) =>
                    el.child(
                      press("atlas-model", "Change model…", (cx) => {
                        const { turn } = this.atlas;
                        this.atlas.send(cx, { type: "atlas.pick_model" }, "atlas-model", () => void (turn === this.atlas.turn && this.atlas.chat()));
                      })
                        .size("sm")
                        .variant("ghost")
                        .disabled(this.atlas.sending.has("atlas-model") || !this.atlas.can("atlas.pick_model")),
                    ),
                  ),
              ),
            ),
        )
        .child(
          Section.new("Safety")
            .children(
              !settings
                ? [note("Not read yet")]
                : facts([
                    ["Permissions", policy.unread.length > 0 ? "Could not be read" : sentence(policy.level)],
                    ["Other choices", policy.within.length > 0 ? plural(policy.within.length, "project") : ""],
                    ["Agent memory", on(settings.memory_on)],
                    ["Mods run", settings.plugins_paused ? "Paused" : on(settings.plugins_on)],
                  ]),
            )
            .child(Row.new().child(this.link("atlas-safety", "Change in Settings", "settings:safety"))),
        ),
    );
  }
}
