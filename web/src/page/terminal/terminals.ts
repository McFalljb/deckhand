// All terminals that this page has: the one on the screen, and the last few that were there. Those go on taking what their programs
// print, so they are as they were when the user comes back. They go with their tab, with the store that counts the tabs, and with the
// pairing.

import type { Core } from "../../net/core.ts";
import type { Grid, TabId, Views } from "../../net/protocol.ts";
import { agentOf } from "../store/select.ts";
import type { Screen } from "./screen.ts";
import { Terminal, type Around, type Draws } from "./terminal.ts";

/** Whether something runs in this tab. If it has no terminal here, that is asked for again when this is another answer. */
function running(views: Views, tab: TabId): string {
  const shows = views.tabs?.[tab]?.shows;
  return shows?.kind === "shell" ? shows.state : `${agentOf(views, tab)?.agent} ${agentOf(views, tab)?.activity.state}`;
}

export class Terminals<S extends Draws = Screen> {
  /** The one that was looked at last is the last. */
  readonly all = new Map<TabId, Terminal<S>>();
  private readonly around: Around;
  private readonly draws: (of: () => Terminal<S>) => S;
  /** So many beside the one on the screen. */
  private readonly kept: () => number;
  private shown: Terminal<S> | null = null;
  private asks = 0;

  constructor(core: Core, page: Pick<Around, "says" | "after">, kept: () => number, draws: (of: () => Terminal<S>) => S) {
    [this.kept, this.draws] = [kept, draws];
    this.around = { ...page, core, number: () => ++this.asks, settled: () => this.trims() };
    core.hear("terminal.attached", (it) => this.all.get(it.tab)?.attached(it));
    core.hear("terminal.gone", (it) => this.all.get(it.tab)?.gone(it));
    core.holdsUnsent(() => [...this.all.values()].some((it) => it.holds));
    core.onLive(() => {
      this.each((it, { tabs }) => tabs?.[it.tab] || this.lets(it));
      [...this.all.values()].reverse().forEach((it) => it.attach());
    });
    core.shown.subscribe(({ welcome, views, link }, before) => {
      if (before.welcome && welcome?.store_epoch !== before.welcome.store_epoch) return this.each((it) => this.lets(it));
      if (views === before.views || link.is !== "live") return;
      this.each((it) => {
        if (!views.tabs?.[it.tab]) this.lets(it);
        else if (it.state.getState().is === "gone" && running(views, it.tab) !== running(before.views, it.tab)) it.attach();
      });
    });
  }
  private each(does: (it: Terminal<S>, views: Views) => void): void {
    for (const it of [...this.all.values()]) does(it, this.around.core.shown.getState().views);
  }

  /** The one of this tab, as it was if it is still here. */
  of(tab: TabId): Terminal<S> {
    const had = this.all.get(tab);
    if (had) return had;
    const it: Terminal<S> = new Terminal(this.around, tab, this.draws(() => it));
    this.all.set(tab, it);
    it.attach();
    return it;
  }
  /** It is on the screen now, in the place of the one before. */
  shows(it: Terminal<S>): void {
    this.shown = it;
    this.all.delete(it.tab);
    this.all.set(it.tab, it);
    this.trims();
  }
  hides(it: Terminal<S>): void {
    if (this.shown === it) this.shown = null; // (the next one is here already, so nobody goes before that is shown)
  }
  private lets(it: Terminal<S>): void {
    this.all.delete(it.tab);
    it.dispose();
  }
  /** (What was typed goes to the core first.) */
  private trims(): void {
    const others = [...this.all.values()].filter((it) => it !== this.shown);
    others.slice(0, Math.max(others.length - this.kept(), 0)).forEach((it) => it.holds || this.lets(it));
  }
  /** The size of what will stand in the place of this tab. */
  gridOf(tab: TabId | null): Grid | null {
    return ((tab && this.all.get(tab)) || this.shown)?.screen.room() ?? null;
  }
}
