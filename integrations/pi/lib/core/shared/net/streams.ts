// Made by scripts/share-link.mjs from web/src/net/streams.ts. Don't edit: change it there, and run the script.

// The channels of one link, and what is too large for a message: a document's text, an image, a view of everything. A
// message says on which channel it comes, how long it is and its hash; its pieces follow there, each with its offset, and
// then the channel closes. Until all of it is there and the hash is right, nobody is shown any of it. A channel is one
// link's own: on the next link its number is another stream's.

import type { StreamFrame } from "./frames.ts";
import type { Grid, Streamed } from "./protocol.ts";
import { Sha256 } from "../sha256.ts";

/**
 * What became of something large. Whoever still wants one that was lost asks for it again. `why`: the link went (`link`),
 * it is said to be larger than such a thing may be, a piece is missing or came twice, or it isn't what was announced.
 */
export type Payload = { readonly end: "whole"; readonly bytes: Uint8Array } | { readonly end: "lost"; readonly why: "link" | "too_large" | "gap" | "damaged" };

export interface Listener {
  frame(frame: StreamFrame): void;
  /** The link went. */
  lost?(): void;
}
/** What a browser says on a terminal's channel: what was typed, or said by the terminal itself (`report`), how much of the output
 *  is dealt with, the size, the focus. */
export type ToTerminal =
  | { readonly kind: "data" | "report"; readonly offset: number; readonly bytes: Uint8Array }
  | { readonly kind: "credit"; readonly bytes: number }
  | { readonly kind: "resize"; readonly offset: number; readonly grid: Grid }
  | { readonly kind: "focus"; readonly gained: boolean };
/** A channel that is open. It is dead once it closed, its link went or it was stopped, and stays that. */
export interface Channel {
  /** `false`: it is dead, and nothing was sent. */
  send(frame: ToTerminal): boolean;
  /** Listens no more. */
  stop(): void;
}

export class Channels {
  private readonly open = new Map<number, Listener>();
  private readonly send: (frame: StreamFrame) => boolean;

  /** `send`: over the link that there is now. */
  constructor(send: (frame: StreamFrame) => boolean) {
    this.send = send;
  }

  /** Every frame of this channel, until it closes or the link goes. */
  listen(channel: number, listener: Listener): Channel {
    // (each listening is one of its own, also if the same listener comes again)
    const mine: Listener = { frame: (frame) => listener.frame(frame), lost: () => listener.lost?.() };
    this.open.set(channel, mine);
    const isOpen = () => this.open.get(channel) === mine;
    return {
      send: (frame) => isOpen() && this.send({ ...frame, channel }),
      stop: () => void (isOpen() && this.open.delete(channel)),
    };
  }

  /** Takes in what was announced, and says once what became of it. `max`: how large this kind of thing may be. */
  receive(of: Streamed, max: number, done: (payload: Payload) => void): void {
    if (of.bytes > max) return done({ end: "lost", why: "too_large" });
    const bytes = new Uint8Array(of.bytes), hash = new Sha256();
    let got = 0;
    const end = (payload: Payload) => {
      channel.stop();
      done(payload);
    };
    const channel = this.listen(of.channel, {
      lost: () => end({ end: "lost", why: "link" }),
      frame: (frame) => {
        if (frame.kind === "close") return end(got === bytes.length && hash.hex() === of.hash ? { end: "whole", bytes } : { end: "lost", why: "damaged" });
        if (frame.kind !== "data" || got + frame.bytes.length > bytes.length) return end({ end: "lost", why: "damaged" });
        if (frame.offset !== got) return end({ end: "lost", why: "gap" });
        bytes.set(frame.bytes, got);
        hash.add(frame.bytes);
        got += frame.bytes.length;
      },
    });
  }

  frame(frame: StreamFrame): void {
    const listener = this.open.get(frame.channel); // (without one: what was given up already)
    if (frame.kind === "close") this.open.delete(frame.channel);
    listener?.frame(frame);
  }

  lost(): void {
    const all = [...this.open.values()];
    this.open.clear();
    for (const listener of all) listener.lost?.();
  }
}
