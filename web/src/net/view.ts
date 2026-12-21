// The page's view stream: it asks for the core's selectors (view.subscribe) once the link is up and
// again when the layout crosses the phone's width, and puts view.full and view.delta in the store.
// The last view stays on screen (stale, inert) while the link is away.

import type { Link } from "../link.ts";
import { applyViewDelta, applyViewFull, patch, type AppStore } from "../store/store.ts";
import type { Profile } from "../store/types.ts";

type ViewLink = Pick<Link, "sendJson" | "onJson">;

export class ViewStream {
  private live = false; // subscribed on this socket: messages before that are not ours
  private full = false; // ...and its first view.full is in
  private offs: (() => void)[];
  private link: ViewLink;
  private store: AppStore;
  constructor(link: ViewLink, store: AppStore) {
    this.link = link;
    this.store = store;
    this.offs = [link.onJson("view.full", (m) => this.onFull(m)), link.onJson("view.delta", (m) => this.onDelta(m))];
  }

  dispose(): void {
    for (const off of this.offs) off();
    this.live = false;
  }

  // The link is up (again): a new socket has no stream.
  start(): void {
    this.full = false;
    this.subscribe();
  }

  // The link went: what still arrives of its stream is not shown.
  stop(): void {
    this.live = this.full = false;
  }

  setProfile(profile: Profile): void {
    if (this.store.getState().ui.profile === profile) return;
    patch(this.store, "ui", { profile });
    if (this.live) this.subscribe();
  }

  private subscribe(): void {
    this.live = this.link.sendJson({ type: "view.subscribe", profile: this.store.getState().ui.profile, platform: "web" });
  }

  private onFull(m: any): void {
    // another width's, asked for before this one: this one's is on its way
    if (!this.live || m.profile !== this.store.getState().ui.profile) return;
    this.full = applyViewFull(this.store, m);
    patch(this.store, "connection", { viewError: this.full ? "" : "This page could not read what Deckhand sent." });
  }

  private onDelta(m: any): void {
    if (!this.live || !this.full) return;
    if (!applyViewDelta(this.store, m)) this.start(); // lost its place: from a full again
  }
}
