// Made by scripts/share-link.mjs from web/src/net/outside.ts. Don't edit: change it there, and run the script.

// Everything around the link that isn't the protocol: the socket, the clock, who we are, and whether anybody looks. Nothing here
// knows a browser, for Pi's extension has the same link (integrations/pi/lib/core/shared). What only a page has is in world.ts.

import type { Client } from "./protocol.ts";

export interface Socket {
  /** Whether what is sent now goes out. */
  isOpen(): boolean;
  /** Bytes that were sent and haven't left yet. */
  waiting(): number;
  send(bytes: Uint8Array): void;
  /** Nothing is heard of it any more. */
  close(): void;
}
export interface OnSocket {
  open(): void;
  /** One frame, all of it. */
  message(data: unknown): void;
  close(): void;
}
export interface Outside {
  /** A socket to the core. */
  dial(on: OnSocket): Socket;
  /** Who says hello, with this key. */
  client(key: string): Client;
  /** `first`: a link that was up for a while dials so soon once, since most of what drops is a blip. Else the next try is after
   *  `ms`, and each one after twice as long, up to `most`. A live link starts that anew, but one that the core ended, or that made
   *  no sense, only if it was up for a while. */
  readonly retry: { readonly first: number; readonly ms: number; readonly most: number };
  /** Does it once, so many ms from now. It returns how to call that off. */
  after(ms: number, then: () => void): () => void;
  /** ms that only go forward. */
  now(): number;
  /** 16 digits 0-9 a-f, at random. */
  random(): string;
  /** What proves who we are: this page's half of the pairing, or a token. */
  key(): string | null;
  forgetKey(): void;
  /** Whether we are still let in. `null`: nobody answered. */
  whoami(): Promise<{ readonly paired: boolean } | null>;
  isVisible(): boolean;
  /** `wake`: it is looked at again, or the network is back. `sleep`: it is out of sight. It returns how to stop listening. */
  onSight(listener: (what: "wake" | "sleep") => void): () => void;
}
