// One atlas_overview read for every Atlas view on this page (per link): the pinned strip
// (Pinned.tsx), Inbox, Insights and Activity & Audit all ask this loader, and reads that overlap
// share one command. While a pinned strip shows, a failed read is tried again after 3, 10 and
// 30 s, then every 60 s, and at once when the page becomes visible again, so an error never stays
// pinned. Reads use link.run: a failure is the caller's inline error, never a toast.

import { useEffect, useState } from "preact/hooks";
import type { App } from "../ctx.ts";
import type { AtlasWireOverview } from "../atlas_wire.gen.ts";

type Result = { ok: boolean; data?: unknown; error?: string };
export interface OverviewState {
  ov: AtlasWireOverview | null;
  undoGen: number; // mounted views reload even if Undo finished on another tab
  err: string;
  pinned: boolean; // a strip shows: it says the error, so a view need not say it again
}

export const OVERVIEW_RETRY_MS = [3_000, 10_000, 30_000];
export const OVERVIEW_SLOW_RETRY_MS = 60_000;
// The retry timer (a test swaps in its own clock).
export const overviewClock = {
  set: (fn: () => void, ms: number): number => window.setTimeout(fn, ms),
  clear: (id: number): void => window.clearTimeout(id),
};

export class OverviewLoader {
  state: OverviewState = { ov: null, undoGen: 0, err: "", pinned: false };
  private listeners = new Set<() => void>();
  private inflight: Promise<Result> | null = null;
  private failures = 0;
  private timer = 0;
  private strips = 0;
  private readonly onVisible = () => {
    if (typeof document !== "undefined" && document.visibilityState === "visible" && this.state.err) void this.load();
  };
  constructor(private run: (cmd: object) => Promise<Result>) {}

  // Even a failed Undo may have restored files. Never reuse a read started before its reply.
  afterUndo() {
    this.inflight = null;
    this.set({ ov: null, undoGen: this.state.undoGen + 1 });
    void this.load();
  }

  load(): Promise<Result> {
    if (this.inflight) return this.inflight;
    this.clearRetry();
    const p = this.run({ type: "atlas_overview" }).then((r) => {
      if (this.inflight !== p) return r;
      this.inflight = null;
      if (r.ok) {
        this.failures = 0;
        this.set({ ov: (r.data || null) as AtlasWireOverview | null, err: "" });
      } else {
        this.failures++;
        this.set({ ov: null, err: r.error || "Could not load Atlas's status" }); // never an old banner under a failed read
        this.scheduleRetry();
      }
      return r;
    });
    this.inflight = p;
    return p;
  }

  // A pinned strip mounts (and the returned function unmounts it).
  pin(): () => void {
    if (this.strips++ === 0) {
      if (typeof document !== "undefined") document.addEventListener("visibilitychange", this.onVisible);
      this.set({});
    }
    return () => {
      if (--this.strips > 0) return;
      this.clearRetry();
      if (typeof document !== "undefined") document.removeEventListener("visibilitychange", this.onVisible);
      this.set({});
    };
  }

  subscribe(fn: () => void): () => void {
    this.listeners.add(fn);
    return () => void this.listeners.delete(fn);
  }

  private set(next: Partial<OverviewState>) {
    this.state = { ...this.state, ...next, pinned: this.strips > 0 };
    for (const fn of [...this.listeners]) fn();
  }
  private scheduleRetry() {
    if (!this.strips || this.timer) return;
    const ms = OVERVIEW_RETRY_MS[this.failures - 1] ?? OVERVIEW_SLOW_RETRY_MS;
    this.timer = overviewClock.set(() => {
      this.timer = 0;
      void this.load();
    }, ms);
  }
  private clearRetry() {
    if (this.timer) overviewClock.clear(this.timer);
    this.timer = 0;
  }
}

const loaders = new WeakMap<object, OverviewLoader>();
export function atlasOverview(app: Pick<App, "link">): OverviewLoader {
  let l = loaders.get(app.link);
  if (!l) loaders.set(app.link, (l = new OverviewLoader((cmd) => app.link.run(cmd) as Promise<Result>)));
  return l;
}

// The overview as it is now, re-rendering on every read.
export function useAtlasOverview(app: Pick<App, "link">): OverviewState {
  const l = atlasOverview(app);
  const [state, setState] = useState(l.state);
  useEffect(() => {
    setState(l.state);
    return l.subscribe(() => setState(l.state));
  }, [l]);
  return state;
}
