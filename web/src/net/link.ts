// The one owner of the connection: it dials, says hello, notices when the other end is gone, and dials again. Each dial
// is a link with a number of its own, and nothing that belongs to an older one is heard any more.

import { readFrame, textOf, writeMessage, type StreamFrame } from "./frames.ts";
import { PROTOCOL, type CoreMessage, type ErrorCode, type Refusal, type Resume, type Welcome } from "./protocol.ts";
import type { Socket, World } from "./world.ts";

/** A link that was up for a while dials this soon once: most of what drops is a blip. */
export const FIRST_RETRY_MS = 100;
/** So long is a while. */
export const STEADY_MS = 1000;
/** Else the next try is after this, and each one after twice as long, up to the most. */
export const RETRY_MS = 1000;
export const RETRY_MOST_MS = 15_000;
/** A page that is looked at and has heard nothing for so long asks, and waits so long for a word. */
export const IDLE_MS = 22_000;
export const IDLE_ANSWER_MS = 3000;
/** The same, when it is looked at again or the network is back. */
export const WAKE_ANSWER_MS = 2500;
/** The core closes with this when the hello hasn't this browser's key. */
export const CLOSED_FOR_KEY = 4401;

/** Refusals of a hello that mean the pairing is gone. */
const NOT_PAIRED: readonly ErrorCode[] = ["not_accepting", "unknown_token"];
/** Those that mean this page is of another build than the core. */
const OTHER_BUILD: readonly ErrorCode[] = ["client_outdated", "core_outdated"];

/**
 * `no`: which link it is; it goes up with each dial. `is`: only while it is `live` are the views those of now, and only
 * then does a command go out. `away`: it comes back by itself, `why` says what went wrong. `unpaired`: pair this browser,
 * then `start`. `stopped`: the core refuses this page, for `refusal`, and trying again is up to the user.
 */
export interface LinkState {
  readonly no: number;
  readonly is: "connecting" | "live" | "away" | "unpaired" | "stopped";
  readonly why?: string;
  readonly refusal?: Refusal;
}

export interface LinkHooks {
  resume(): Resume;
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
  /** What the next pong proves, for its ping. */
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
  /** Until when a word has to come, and how to call that off. `null`: nobody asked, or it came. */
  private deadline: { readonly at: number; readonly off: () => void } | null = null;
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
  stop(refusal?: Refusal): void {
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
    this.retryMs = RETRY_MS;
    if (this.state.is !== "live") this.say("live");
    return isFirst;
  }
  /** The views have to come whole again. */
  stale(): void {
    this.say("away");
  }
  /** What came can't be so. Whatever is wrong, a new link begins with everything whole. */
  broken(why: string): void {
    this.retry(why, false);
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
        close: (code) => mine() && this.closed(code),
      });
    } catch {
      return this.retry("This browser can't connect to Deckhand.", false);
    }
    this.heardAt = this.world.now();
    this.watch();
  }
  private hello(key: string): void {
    this.socket!.send(writeMessage({ type: "hello", protocol: PROTOCOL, client: { kind: "browser", key }, resume: this.hooks.resume() }));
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
  /** `steady`: it was up for a while. */
  private retry(why: string, steady: boolean): void {
    this.drop();
    if (this.held) return;
    this.say("away", { why });
    this.retryTimer = this.world.after(steady ? FIRST_RETRY_MS : this.retryMs, () => this.dial());
    if (!steady) this.retryMs = Math.min(this.retryMs * 2, RETRY_MOST_MS);
  }

  private closed(code: number): void {
    const { welcomed, liveAt } = this;
    if (code === CLOSED_FOR_KEY) return this.refusedKey();
    this.retry(welcomed ? "The connection dropped." : "Deckhand isn't answering.", liveAt !== null && this.world.now() - liveAt >= STEADY_MS);
    if (welcomed) return;
    // It didn't let us in: maybe this browser isn't paired any more.
    const { no } = this.state;
    void this.world.whoami().then((who) => {
      if (who && !who.paired && !this.held && this.state.no === no) this.unpaired("Deckhand doesn't let this browser in any more.");
    });
  }
  /** Only the key that was refused is forgotten. Another tab may have paired this browser again meanwhile, or have
   *  forgotten the key already. */
  private refusedKey(): void {
    const key = this.world.key();
    if (key !== null && key !== this.key) return this.retry("This browser was paired again.", false);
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
    if (this.welcomed) return this.hooks.message(message);
    if (message.type === "refused") return this.refused(message.refusal);
    if (message.type !== "welcome") return this.broken("Deckhand didn't say welcome.");
    this.welcomed = true;
    this.hooks.welcome(message);
  }
  private refused(refusal: Refusal): void {
    if (NOT_PAIRED.includes(refusal.code)) this.refusedKey();
    else if (OTHER_BUILD.includes(refusal.code)) this.hooks.otherBuild(refusal);
    else this.retry(refusal.message, false);
  }

  // ---- whether the other end is still there

  /** Something came. Whatever it is, that is an answer: whoever asks after this waits for another. */
  private isThere(): void {
    this.heardAt = this.world.now();
    if (!this.deadline) return;
    this.deadline.off();
    this.deadline = null;
    this.watch();
  }
  private sleep(): void {
    this.idleTimer();
    this.deadline?.off();
    this.deadline = null;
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
      if (this.world.now() - this.heardAt >= IDLE_MS) return this.probe(IDLE_ANSWER_MS);
      if (this.hooks.isWaiting()) this.ping();
      this.watch();
    });
  }
  private ping(): void {
    this.send(writeMessage({ type: "ping", n: this.hooks.mark() }));
  }
  /** Asks for a word. One that is waited for already has to come when it had to, or sooner. */
  private probe(ms: number): void {
    this.ping();
    const at = this.world.now() + ms;
    if (this.deadline && this.deadline.at <= at) return;
    this.deadline?.off();
    const off = this.world.after(ms, () => {
      this.retryMs = RETRY_MS;
      this.say("away", { why: "Deckhand isn't answering." });
      this.dial();
    });
    this.deadline = { at, off };
  }
}
