// The channels of one link, and what is too large for a message: a document's text, an image, a view of everything. A
// message says on which channel it comes, how long it is and its hash; its pieces follow there, each with its offset, and
// then the channel closes. Until all of it is there and the hash is right, nobody is shown any of it. A channel is one
// link's own: on the next link its number is another stream's.

import type { StreamFrame } from "./frames.ts";
import type { Streamed } from "./protocol.ts";
import { Sha256 } from "../sha256.ts";

/**
 * What became of something large. Whoever still wants one that was lost asks for it again. `why`: the link went (`link`),
 * it is said to be larger than such a thing may be, a piece is missing or came twice, or it isn't what was announced.
 */
export type Payload = { readonly end: "whole"; readonly bytes: Uint8Array } | { readonly end: "lost"; readonly why: "link" | "too_large" | "gap" | "damaged" };

interface Listener {
  frame(frame: StreamFrame): void;
  /** The link went. */
  lost(): void;
}

export class Channels {
  private readonly open = new Map<number, Listener>();

  /** Every frame of this channel, until it closes or the link goes. It returns how to stop listening. */
  listen(channel: number, listener: Listener): () => void {
    this.open.set(channel, listener);
    return () => {
      if (this.open.get(channel) === listener) this.open.delete(channel);
    };
  }

  /** Takes in what was announced, and says once what became of it. `max`: how large this kind of thing may be. */
  receive(of: Streamed, max: number, done: (payload: Payload) => void): void {
    if (of.bytes > max) return done({ end: "lost", why: "too_large" });
    const bytes = new Uint8Array(of.bytes), hash = new Sha256();
    let got = 0;
    const end = (payload: Payload) => {
      stop();
      done(payload);
    };
    const stop = this.listen(of.channel, {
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
    for (const listener of all) listener.lost();
  }
}
