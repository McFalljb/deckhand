// The one owner of the connection: it dials, says hello, notices when the other end is gone, and dials again. Each dial
// is a link with a number of its own, and nothing that belongs to an older one is heard any more.

import { readFrame, textOf, writeMessage, type StreamFrame } from "./frames.ts";
import { PROTOCOL, type CoreMessage, type ErrorCode, type ClientRun, type Refusal, type Welcome } from "./protocol.ts";
import type { Socket, World } from "./world.ts";

/** A link that was up for a while dials this soon once: most of what drops is a blip. */
export const FIRST_RETRY_MS = 100;
/** So long is a while. */
export const STEADY_MS = 1000;
/** Else the next try is after this, and each one after twice as long, up to the most. A live link starts that anew, but one
 *  that the core ended, or that made no sense, only if it was up for a while. */
export const RETRY_MS = 1000;
export const RETRY_MOST_MS = 15_000;
/** A page that is looked at and has heard nothing for so long asks, and a link that is silent for so long then is dead. */
export const IDLE_MS = 22_000;
export const IDLE_ANSWER_MS = 3000;
/** The same, when it is looked at again or the network is back. */
export const WAKE_ANSWER_MS = 2500;
/** A link that isn't silent, and doesn't answer either, is dead after this. (A pong doesn't wait for the pieces of a large
 *  view or text: the core sends messages first.) */
export const ANSWER_MOST_MS = 30_000;
/**
 * What to do when the core ends a link, by the code in its last message (promise 6, `message.rs` in the protocol crate).
 * `forget`: the pairing is gone. `reload`: this page is of another build. It loads itself anew once if nothing would be lost
 * with it, and else it is as `stop`. `stop`: the pairing holds, and only the user tries again. `new_run`: this run of the
 * page is somebody else's, so it begins another. For all others it comes back by itself.
 */
const AFTER: { readonly [C in ErrorCode]?: "forget" | "reload" | "stop" | "new_run" } = {
  not_accepting: "forget", unknown_token: "forget",
  client_outdated: "reload", core_outdated: "reload",
  switched_off: "stop", not_deckhand: "stop", bad_message: "stop", hello_first: "stop", too_large: "stop",
  already_exists: "new_run",
};

/**
 * `no`: which link it is; it goes up with each dial. `is`: only while it is `live` are the views those of now, and only
 * then does a command go out. `away`: it comes back by itself, `why` says what went wrong. `unpaired`: pair this browser,
 * then `start`. `stopped`: the core doesn't want this page now, for `refusal`. Nothing dials but `start`: offer it, and
 * `Core.reload` too if its code is `client_outdated` or `core_outdated`. What was asked is still open.
 */
export interface LinkState {
  readonly no: number;
  readonly is: "connecting" | "live" | "away" | "unpaired" | "stopped";
  readonly why?: string;
  readonly refusal?: Refusal;
}

export interface LinkHooks {
  /** Which run of the page this is, for the hello. */
  run(): ClientRun;
  /** Another one: the core says that this one is somebody else's. */
  beginRun(): void;
  welcome(welcome: Welcome): void;
  message(message: CoreMessage): void;
  frame(frame: StreamFrame): void;
  /** Nothing comes over the old one any more. */
  lost(): void;
  /** The pairing is gone, or another one took its place. */
  forget(): void;
  /** The core refuses a page of this build. */
  otherBuild(refusal: Refusal): void;
  state(state: LinkState): void;
  /** The number of the next ping. Each has a higher one than all before it on this link. */
  mark(): number;
  /** Whether something was sent to which nothing was said yet. */
  isWaiting(): boolean;
}

export class Link {
  private state: LinkState = { no: 0, is: "connecting" };
  private socket: Socket | null = null;
  private welcomed = false;
  /** When the first whole view came over this link. */
  private liveAt: number | null = null;
  /** Until `start`: before the first, and after what only the user can put right. */
  private held = true;
  private key: string | null = null;
  private retryMs = RETRY_MS;
  private heardAt = 0;
  private retryTimer = () => {};
  private idleTimer = () => {};
  /** The ping whose pong is waited for, and until when: `at`, or `ms` after whatever else comes, but not after `most`. */
  private asked: { readonly n: number; readonly ms: number; readonly most: number; readonly at: number; readonly off: () => void } | null = null;
  private readonly offSight: () => void;
  private readonly world: World;
  private readonly hooks: LinkHooks;

  constructor(world: World, hooks: LinkHooks) {
    this.world = world;
    this.hooks = hooks;
    this.offSight = world.onSight((what) => (what === "wake" ? this.wake() : this.sleep()));
  }

  /** Dials now: at first, after pairing, and when the user says try again. */
  start(): void {
    this.held = false;
    this.retryMs = RETRY_MS;
    this.say("connecting");
    this.dial();
  }
  /** Until `start`. What isn't over stays open: the next link asks what became of it. */
  stop(refusal: Refusal): void {
    this.held = true;
    this.drop();
    this.say("stopped", { refusal });
  }
  unpaired(why?: string): void {
    this.held = true;
    this.drop();
    this.hooks.forget();
    this.key = null;
    this.say("unpaired", { why });
  }
  dispose(): void {
    this.held = true;
    this.drop();
    this.offSight();
  }

  /** `false`: there is no link that was let in, and nothing was sent. */
  send(message: Uint8Array): boolean {
    if (!this.welcomed || !this.socket?.isOpen()) return false;
    this.socket.send(message);
    return true;
  }
  /** Bytes that haven't left yet: whoever sends much waits while they are many. */
  waiting(): number {
    return this.socket?.waiting() ?? 0;
  }

  /** A whole view came. Whether it is the first of this link. */
  live(): boolean {
    const isFirst = this.liveAt === null;
    this.liveAt ??= this.world.now();
    if (this.state.is !== "live") this.say("live");
    return isFirst;
  }
  /** The views have to come whole again. */
  stale(): void {
    this.say("away");
  }
  /** What came can't be so. Whatever is wrong, a new link begins with everything whole. */
  broken(why: string): void {
    this.retry(why);
  }

  private say(is: LinkState["is"], more: { why?: string; refusal?: Refusal } = {}): void {
    this.state = { no: this.state.no, is, ...more };
    this.hooks.state(this.state);
  }

  // ---- the socket

  private dial(): void {
    this.drop();
    const key = this.world.key();
    if (key === null) return this.unpaired("This browser isn't paired with Deckhand.");
    if (this.key !== null && this.key !== key) this.hooks.forget(); // paired anew, maybe in another tab of this browser
    this.key = key;
    const no = this.state.no + 1;
    this.state = { ...this.state, no };
    this.hooks.state(this.state);
    const mine = () => this.state.no === no && this.socket !== null;
    try {
      this.socket = this.world.dial({
        open: () => mine() && this.hello(key),
        message: (data) => mine() && this.message(data),
        close: () => mine() && this.closed(),
      });
    } catch {
      return this.retry("This browser can't connect to Deckhand.");
    }
    this.heardAt = this.world.now();
    this.watch();
  }
  private hello(key: string): void {
    this.socket!.send(writeMessage({ type: "hello", protocol: PROTOCOL, client: { kind: "browser", key }, run: this.hooks.run() }));
  }
  private drop(): void {
    this.retryTimer();
    this.sleep();
    const { socket } = this;
    this.socket = null;
    this.welcomed = false;
    this.liveAt = null;
    if (!socket) return;
    socket.close();
    this.hooks.lost();
  }
  /** `isDrop`: the link just went, and neither end had anything against it. */
  private retry(why: string, isDrop = false): void {
    const wasLive = this.liveAt !== null, wasSteady = wasLive && this.world.now() - this.liveAt! >= STEADY_MS;
    this.drop();
    if (this.held) return;
    this.say("away", { why });
    if (isDrop ? wasLive : wasSteady) this.retryMs = RETRY_MS;
    const isSoon = isDrop && wasSteady;
    this.retryTimer = this.world.after(isSoon ? FIRST_RETRY_MS : this.retryMs, () => this.dial());
    if (!isSoon) this.retryMs = Math.min(this.retryMs * 2, RETRY_MOST_MS);
  }

  private closed(): void {
    const { welcomed } = this;
    this.retry(welcomed ? "The connection dropped." : "Deckhand isn't answering.", true);
    if (welcomed) return;
    // It didn't let us in: maybe this browser isn't paired any more.
    const { no } = this.state;
    void this.world.whoami().then((who) => {
      if (who && !who.paired && !this.held && this.state.no === no) this.unpaired("Deckhand doesn't let this browser in any more.");
    });
  }
  /** Only the key that was refused is forgotten. Another tab may have paired this browser again meanwhile, or have
   *  forgotten the key already. */
  private notLetIn(): void {
    const key = this.world.key();
    if (key !== null && key !== this.key) return this.retry("This browser was paired again.");
    if (key !== null) this.world.forgetKey();
    this.unpaired("Deckhand doesn't let this browser in any more.");
  }

  private message(data: unknown): void {
    // (typeof: the buffer can be of another realm)
    const frame = typeof data === "object" && data !== null ? readFrame(new Uint8Array(data as ArrayBuffer)) : null;
    if (!frame) return this.broken("Deckhand sent something that isn't a frame.");
    this.isThere();
    if (frame.kind === "unknown") return;
    if (frame.kind !== "message") return this.hooks.frame(frame);
    let message: CoreMessage;
    try {
      message = JSON.parse(textOf(frame.bytes));
    } catch {
      return this.broken("Deckhand sent something that can't be read.");
    }
    if (message.type === "refused") return this.refused(message.refusal);
    if (this.welcomed === (message.type === "welcome")) return this.broken("Deckhand has to say welcome first, and only then.");
    if (message.type === "pong") this.answered(message.n);
    if (message.type !== "welcome") return this.hooks.message(message);
    this.welcomed = true;
    this.answered(Infinity); // (no ping went before it)
    this.hooks.welcome(message);
  }
  private refused(refusal: Refusal): void {
    const what = AFTER[refusal.code];
    if (what === "forget") return this.notLetIn();
    if (what === "reload") return this.hooks.otherBuild(refusal);
    if (what === "stop") return this.stop(refusal);
    if (what === "new_run") this.hooks.beginRun();
    this.retry(refusal.message);
  }

  // ---- whether the other end is still there

  /** Something came. That is no answer: it can have been under way since before the link died. But the answer can be behind
   *  it, so it gets more time. */
  private isThere(): void {
    const now = (this.heardAt = this.world.now());
    if (this.asked) this.waitUntil(Math.max(this.asked.at, now + this.asked.ms), this.asked);
  }
  private answered(n: number): void {
    if (!this.asked || n < this.asked.n) return;
    this.sleep();
    this.watch();
  }
  private sleep(): void {
    this.idleTimer();
    this.asked?.off();
    this.asked = null;
  }
  private wake(): void {
    if (this.held) return;
    if (this.socket) return this.probe(WAKE_ANSWER_MS);
    this.retryMs = RETRY_MS;
    this.dial();
  }
  /** Asks when nothing was heard for long, from the dial on. A core that says much, and nothing to what it was sent, is
   *  asked too: its pong tells (`Requests.proves`). */
  private watch(): void {
    this.idleTimer();
    if (!this.world.isVisible()) return;
    const left = this.heardAt + IDLE_MS - this.world.now();
    this.idleTimer = this.world.after(Math.max(left, 0), () => {
      if (this.world.now() - this.heardAt >= IDLE_MS || this.hooks.isWaiting()) this.probe(IDLE_ANSWER_MS);
      else this.watch();
    });
  }
  /** Asks. If one is waited for already, its time stays, and this one is waited for too. */
  private probe(ms: number): void {
    const n = this.hooks.mark(), at = this.world.now() + ms;
    this.send(writeMessage({ type: "ping", n }));
    const { at: before, most } = this.asked ?? { at, most: this.world.now() + ANSWER_MOST_MS };
    this.waitUntil(Math.min(at, before), { n, ms, most });
  }
  private waitUntil(when: number, { n, ms, most }: { readonly n: number; readonly ms: number; readonly most: number }): void {
    const at = Math.min(when, most);
    this.asked?.off();
    const off = this.world.after(at - this.world.now(), () => {
      this.retryMs = RETRY_MS;
      this.say("away", { why: "Deckhand isn't answering." });
      this.dial();
    });
    this.asked = { n, ms, most, at, off };
  }
}
