// Fleet: who needs the user, and this Mac and every machine with its sessions and jobs.

import { Badge, Card, EmptyState, Icon, ListDetailShell, Row, ScrollArea, Section, Stack, StatusPill, Text } from "deckhand-ui";
import { shallow } from "../../lib/store.js";
import { store, watch } from "deckhand";
import { ask } from "./ask.js";
import { entry, facts, line, note, plural, press, sentence } from "./words.js";

/** @type {Record<number, [import("./words.js").Tone, string]>} */
const WHY = { 1: ["warning", "Waiting for you"], 2: ["danger", "Error"], 3: ["info", "Question"], 4: ["accent", "Unread"] };
const HARNESS = { pi: "pi", claude: "claude", codex: "codex", agy: "antigravity", copilot: "copilot" };
const NEEDS = "needs";

/** The agents that need the user, the most pressing first. */
export const needing = (agents) => (agents?.items ?? []).filter((one) => WHY[one.fleet_rank]).sort((a, b) => a.fleet_rank - b.fleet_rank || a.tab - b.tab);

/** This Mac and every machine it is linked to, each with its open sessions and its jobs. */
export function hosts({ workspaces, sessions, jobs }) {
  const linked = workspaces.machines_enabled === false ? [] : (workspaces.machines ?? []);
  const open = (sessions.open ?? []).filter((one) => !one.home);
  return [{ no: 0, name: workspaces.host || "This Mac", status: "online", label: "This Mac" }, ...linked].map((one) => ({
    ...one,
    sessions: open.filter((session) => (session.machine ?? 0) === one.no),
    jobs: one.no === 0 ? (jobs.items ?? []) : (jobs.remote ?? []).filter((job) => job.machine === one.no),
  }));
}

/** @returns {[import("./words.js").Tone, string]} */
const link = ({ no, status, label }) => [status === "online" ? "success" : status === "offline" ? "danger" : status === "connecting" ? "accent" : "neutral", no === 0 ? "This Mac" : label || sentence(status) || "Unknown"];

/** A pill under a name, as wide as its word. */
const pill = (/** @type {[import("./words.js").Tone, string]} */ [tone, word]) => Row.new().child(StatusPill.new(tone, word));

export class Fleet {
  constructor(atlas) {
    this.atlas = atlas;
    this.seen = watch((s) => [s.workspaces, s.sessions.open, s.jobs, s.agents], shallow);
    this.chosen = NEEDS;
    this.peeked = 0; // the agent whose last words are shown
  }

  shown() {}

  hidden() {
    this.peeked = 0;
  }

  render() {
    const all = hosts(store.getState());
    const calls = needing(store.getState().agents);
    const chosen = all.find((one) => one.no === this.chosen);
    const choose = (id) => (cx) => ((this.chosen = id), cx.notify());
    const shell = ListDetailShell.new("atlas-fleet", "Fleet")
      .count(all.length)
      .list_width(300, 240, 460)
      .row(entry("Needs you", !chosen, choose(NEEDS), calls.length > 0 ? pill(["warning", plural(calls.length, "agent")]) : note("Nobody waits")));
    for (const one of all) shell.row(entry(one.name, one === chosen, choose(one.no), pill(link(one)), note([plural(one.sessions.length, "session"), plural(one.jobs.length, "job")].join(" · "))));
    if (all.length === 1) shell.row(Row.new().inset("sm").child(note("No other machine is linked.")));
    return shell.action(press("fleet-settings", "Machines…", () => this.atlas.leave({ type: "set_focus", widget: "settings:machines" })).size("sm").variant("ghost")).detail(chosen ? this.machine(chosen, calls) : this.needs(calls, all));
  }

  needs(calls, all) {
    const names = new Map(all.flatMap((one) => one.sessions.map((session) => [session.id, [session.title || "Untitled session", all.length > 1 ? one.name : ""]])));
    return ScrollArea.new("fleet-needs").child(
      Stack.new()
        .inset("lg")
        .spacing("lg")
        .child(
          Row.new()
            .spacing("sm")
            .child(press("fleet-next", "Go to the next", () => this.atlas.leave({ type: "next_needing_you" })).variant("primary").disabled(calls.length === 0))
            .child(press("fleet-deck", "Show no session", () => this.atlas.leave({ type: "show_no_session" })).tooltip("Every session keeps running")),
        )
        .when(calls.length === 0, (el) => el.child(EmptyState.new("Nothing needs you").icon("circle-check")))
        .children(calls.map((one) => this.agent(one, ...(names.get(one.session) ?? ["Atlas", ""])))),
    );
  }

  agent(one, title, where) {
    const peeked = this.peeked === one.tab;
    return Card.new()
      .child(
        Row.new()
          .spacing("sm")
          .child(Icon.new(HARNESS[one.harness] ?? "bot"))
          .child(Text.new(title).weight("medium").flex_1().min_w_0())
          .child(StatusPill.new(...WHY[one.fleet_rank]))
          .child(press(`fleet-peek-${one.tab}`, peeked ? "Hide" : "Peek", (cx) => ((this.peeked = peeked ? 0 : one.tab), cx.notify())).size("sm").variant("ghost"))
          .child(press(`fleet-open-${one.tab}`, "Open", () => this.atlas.leave({ type: "focus_tab", tab_id: one.tab })).size("sm")),
      )
      .child(note([sentence(one.harness), one.model, where].filter(Boolean).join(" · ")))
      .when(peeked, (el) => el.child(line(one.last_message || "It has not said anything yet.")));
  }

  machine(one, calls) {
    const online = one.status === "online";
    const busy = one.status === "connecting";
    const first = one.sessions[0];
    return ScrollArea.new(`fleet-machine-${one.no}`).child(
      Stack.new()
        .inset("lg")
        .spacing("lg")
        .child(
          Row.new()
            .justify("between")
            .child(Row.new().spacing("sm").child(Text.new(one.name).size("lg").weight("semibold")).child(StatusPill.new(...link(one))))
            .child(
              Row.new()
                .spacing("sm")
                .when(one.no !== 0, (el) => el.child(press("fleet-connect", busy ? "Connecting…" : online ? "Reconnect" : "Connect", (cx) => ask(cx, { type: "machine_connect", no: one.no })).icon("refresh-cw").disabled(busy)))
                .child(press("fleet-focus", "Open its first session", () => this.atlas.leave({ type: "focus_session", session: first.id })).disabled(!online || !first)),
            ),
        )
        .when(one.no !== 0, (el) => el.child(Card.new().children(facts([["System", one.os], ["Needs", one.action], ["Harnesses", Object.keys(one.harnesses ?? {}).filter((name) => one.harnesses[name]).map(sentence).join(", ")]]))))
        .child(
          Section.new("Sessions")
            .count(one.sessions.length)
            .when(one.sessions.length === 0, (el) => el.child(note(online ? "No session is open." : "Its sessions show once it is connected.")))
            .children(
              one.sessions.map((session) => {
                const call = calls.find((agent) => agent.session === session.id);
                return Row.new()
                  .spacing("sm")
                  .inset("sm", "xs")
                  .label(`Open ${session.title || "Untitled session"}`)
                  .disabled(!online)
                  .on_click(() => this.atlas.leave({ type: "focus_session", session: session.id }))
                  .child(Icon.new(HARNESS[session.harness ?? session.agent] ?? "bot").ink("secondary"))
                  .child(Text.new(session.title || "Untitled session").flex_1().min_w_0())
                  .child(call ? StatusPill.new(...WHY[call.fleet_rank]) : session.working ? StatusPill.new("accent", "Working") : StatusPill.new("neutral", "Quiet"));
              }),
            ),
        )
        .child(
          Section.new("Jobs")
            .count(one.jobs.length)
            .action(press("fleet-jobs", "Open Jobs", () => this.atlas.jobs()).size("sm"))
            .when(one.jobs.length === 0, (el) => el.child(note("No jobs.")))
            .children(
              one.jobs.map((job) =>
                Row.new()
                  .spacing("sm")
                  .inset("sm", "xs")
                  .child(Text.new(job.name).flex_1().min_w_0())
                  .child(Text.new(job.schedule_text || job.schedule || "").size("sm").ink("muted"))
                  .child(job.running ? Badge.new("Running").tone("accent") : Badge.new(job.paused ? "Paused" : job.enabled ? "Enabled" : "Disabled")),
              ),
            ),
        ),
    );
  }
}
