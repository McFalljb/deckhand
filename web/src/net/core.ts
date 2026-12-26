// The page's one door to the core. It has one link, one copy of the views and one record for each command, and everything
// a screen shows of the core is read out of `shown`.
//
// How a screen uses it:
//
//   const core = new Core(); // one for the whole page
//   core.holdsUnsent(() => draft !== ""); // what was typed and not sent. An edit that was sent counts by itself until it ends
//   core.onLive(() => core.tell({ type: "terminal.attach", tab, formats: ["vt"] })); // each link has to be told
//   core.hear("terminal.attached", (on) => (terminal = core.channel(on, listener))); // one for each, and at once
//   core.start();
//   core.shown.subscribe(({ views, link }) => draw(views, link.is === "live"));
//   const ask = asks(core.shown.getState()).find((it) => it.kind === "confirm");
//   if (ask?.may === "yes_or_no") void core.decide(ask, true); // a second click sends nothing
//   const opened = await core.run("doc.open", { target: { kind: "path", path } });
//   if (opened.end === "ok") text = await core.payload(opened.reply.text); // `lost`: open it again. `unknown`: say so
//
// Five lives go on here, and none is taken for another:
//
//   life          begins                      ends                                 its owner, and what goes with it
//   the build     with its first welcome      when the page is loaded anew         `Core.version`: nothing else ends it, no pairing either
//   the pairing   with the first dial that    when the core doesn't let it in,     `Link.key`. With it go the views, the welcome, all requests
//                 has its key                 another key is there, or the user    and the run in their ids (`forget`)
//                                             takes it back
//   a link        with a dial                 with the next, or when it is lost    `Link.state.no`. With it go the channels, a view that comes in
//                                                                                  pieces and what the core was being asked (`lost`)
//   a request     when it is sent             when its promise is kept             `Requests.table`: it outlives links, also a refused one, and no
//                                                                                  pairing
//   a stream      with the message that       when it closes, or with its link     `Channels`: it is of the link that announced it, and of no other
//                 announces it

import { createStore, type StoreApi } from "zustand/vanilla";
import type { Confirm } from "./asks.ts";
import { textOf, writeFrame, writeMessage, writeRequest } from "./frames.ts";
import { Link, type LinkState } from "./link.ts";
import { DOC_BYTES_MAX, IMAGE_BYTES_MAX, VIEWS_BYTES_MAX, type ClientMessage, type Command, type CommandName, type Commands, type CoreMessage, type Refusal, type RequestId, type Streamed, type TerminalAttached, type ViewLarge, type ViewName, type Views, type Welcome } from "./protocol.ts";
import { covers, delta, full, NOTHING, VIEW_NAMES, type Replica } from "./replica.ts";
import { Requests, type Ended, type NotRun, type Open } from "./requests.ts";
import { Channels, type Channel, type Listener, type Payload } from "./streams.ts";
import { browserWorld, type World } from "./world.ts";

export interface Shown {
  /** The last whole ones. They are those of now only while `link.is` is `live`; else show them, and let nobody act on them. */
  readonly views: Views;
  readonly link: LinkState;
  /** Who the core is, and which commands it takes from this browser. `null` until the first link. */
  readonly welcome: Welcome | null;
  /** The commands that haven't ended. */
  readonly open: ReadonlyMap<RequestId, Open>;
  /** The core is of another version than this page, and something here is unsent: offer `core.reload()`. */
  readonly otherVersion: boolean;
}

/** What a page tells the core without an answer. It holds for one link: tell it again in `onLive`. */
export type Told = Extract<ClientMessage, { type: "panes" | "facts" | "terminal.attach" | "terminal.detach" | "events.subscribe" | "events.unsubscribe" }>;
/** What the core says by itself. */
export type Heard = Extract<CoreMessage, { type: "doc.patch" | "doc.anew" | "doc.syntax" | "terminal.attached" | "terminal.gone" | "event" | "missed" | "toast" }>;
type HeardAs<T extends Heard["type"]> = Extract<Heard, { type: T }>;

/** What `run` takes. A yes and a no are for a row that somebody read: `decide`. */
export type Runs = Exclude<CommandName, "confirm.accept" | "confirm.cancel">;
const ONLY_DECIDED: readonly CommandName[] = ["confirm.accept", "confirm.cancel"];
export interface RunOptions {
  /** Only on the link of this number: `not_run` if there is another one by now, and never sent again. */
  readonly link?: number;
}

/** Where a reply names something large, and how large that may be. (A missing one doesn't compile.) */
type Large<R> = { [F in keyof R]-?: [NonNullable<R[F]>] extends [never] ? never : NonNullable<R[F]> extends Streamed ? F : never }[keyof R];
type WithLarge = { [C in CommandName]: [Large<Commands[C]["reply"]>] extends [never] ? never : C }[CommandName];
const LARGE: { readonly [C in WithLarge]: { readonly [F in Large<Commands[C]["reply"]>]: number } } = {
  "doc.open": { text: DOC_BYTES_MAX },
  "doc.compare": { text: DOC_BYTES_MAX },
  "doc.recover": { text: DOC_BYTES_MAX, disk: DOC_BYTES_MAX },
  "doc.image": { image: IMAGE_BYTES_MAX },
};

/** Of no pairing. */
const EMPTY = { views: {}, welcome: null, open: new Map<RequestId, Open>(), otherVersion: false };

export class Core {
  readonly shown: StoreApi<Shown> = createStore<Shown>(() => ({ ...EMPTY, link: { no: 0, is: "connecting" } }));
  private readonly world: World;
  private readonly wanted: readonly ViewName[];
  private readonly link: Link;
  private readonly requests: Requests;
  private readonly channels: Channels;
  /** What the listeners are being told now. */
  private telling: CoreMessage | null = null;
  private replica: Replica = NOTHING;
  /** A whole view was asked for and isn't here. */
  private awaiting = false;
  /** The one that comes in pieces now. */
  private large: ViewLarge | null = null;
  private readonly payloads = new WeakMap<Streamed, Promise<Payload>>();
  private readonly listeners = new Map<string, Set<(message: never) => void>>();
  private readonly onLives = new Set<() => void>();
  private readonly unsents = new Set<() => boolean>();
  /** Of the core that this page came from: the one of its first welcome. */
  private version: { readonly is: string | undefined } | null = null;

  /** `views`: those the page shows, one at least. */
  constructor(world: World = browserWorld, views: readonly [ViewName, ...ViewName[]] = VIEW_NAMES) {
    this.world = world;
    this.wanted = views;
    this.channels = new Channels((frame) => this.link.send(writeFrame(frame)));
    this.requests = new Requests({
      newRun: () => world.random(),
      send: (message) => this.link.send(message),
      encode: writeRequest,
      covers: (needed) => covers(this.replica, needed),
      answered: (command, reply) => this.expect(command, reply),
      moved: () => this.publish(this.shown.getState().views),
    });
    this.link = new Link(world, {
      run: () => this.requests.inHello(),
      beginRun: () => this.requests.giveUp(),
      welcome: (welcome) => this.welcome(welcome),
      message: (message) => this.message(message),
      frame: (frame) => this.channels.frame(frame),
      lost: () => this.lost(),
      forget: () => this.forget(),
      otherBuild: (refusal) => this.otherBuild(refusal),
      state: (link) => this.shown.setState({ link }),
      mark: () => this.requests.mark(),
      isWaiting: () => this.requests.isWaiting,
    });
  }

  // ---- for the screens

  /** Connects: when the page opens, after pairing, and when the user says try again. */
  start(): void {
    this.link.start();
  }
  /** The user took the pairing back, here. */
  unpaired(): void {
    this.link.unpaired();
  }
  dispose(): void {
    this.requests.giveUp();
    this.link.dispose();
  }

  /** Whether this browser may run the command now. */
  can(command: CommandName): boolean {
    return can(this.shown.getState(), command);
  }

  /**
   * Runs a command as the user. The promise never fails, and says how the command ended, once the views show it. That
   * can take long: until the user agreed, or a lost link is back. `shown.open` has it until then.
   */
  run<C extends Runs>(type: C, args: Commands[C]["arguments"], { link }: RunOptions = {}): Promise<Ended<C>> {
    return ONLY_DECIDED.includes(type) ? didNothing("not_allowed") : this.send(type, args, link);
  }
  private send<C extends CommandName>(type: C, args: Commands[C]["arguments"], link: number | undefined): Promise<Ended<C>> {
    const now = this.shown.getState();
    if (now.link.is !== "live") return didNothing("offline");
    if (link !== undefined && link !== now.link.no) return didNothing("link_lost");
    if (!can(now, type)) return didNothing("not_allowed");
    return this.requests.send({ ...args, type } as unknown as Command, link !== undefined) as Promise<Ended<C>>;
  }

  /** The user's yes or no to a command that waits for it. It goes only on the link and for the row that they read, and only
   *  one at a time: a second click sends nothing. */
  decide({ row, may, link }: Confirm, yes: boolean): Promise<Ended<"confirm.accept" | "confirm.cancel">> {
    const { views, link: now } = this.shown.getState();
    const { ask, asked } = row;
    if (now.is !== "live") return didNothing("offline");
    if (now.no !== link || may === "not_now") return didNothing("link_lost");
    if (views.confirmations?.[ask] !== row || this.requests.isDecided(ask)) return didNothing("changed");
    if (yes && may === "yes_or_no") return this.send("confirm.accept", { ask, token: asked.token! }, link);
    return yes || may === "nothing_here" ? didNothing("not_allowed") : this.send("confirm.cancel", { ask }, link);
  }

  /** The bytes that a reply speaks of, once all of them are there. */
  payload(of: Streamed): Promise<Payload> {
    return this.payloads.get(of) ?? Promise.resolve({ end: "lost", why: "link" });
  }

  /** `false`: no link was let in, and nothing was told. (While the views come whole again it goes, and so does what
   *  is said on a channel: no `onLive` comes after that.) */
  tell(message: Told): boolean {
    return this.link.send(writeMessage(message));
  }
  /** Calls the listener for each such message, as it comes: also before an answer that still waits for its view. */
  hear<T extends Heard["type"]>(type: T, listener: (message: HeardAs<T>) => void): () => void {
    let all = this.listeners.get(type);
    if (!all) this.listeners.set(type, (all = new Set()));
    return added(all, listener);
  }
  /** Calls the listener each time that a new link is live, with its views in `shown`. */
  onLive(listener: () => void): () => void {
    return added(this.onLives, listener);
  }

  /** The terminal that `terminal.attached` speaks of. Call it once for each, while that is heard: its frames come right after
   *  it, and later the number can be another terminal's, so what you get then is dead. What comes back is the only way to
   *  send there, and is dead with the channel or its link. */
  channel(on: TerminalAttached, listener: Listener): Channel {
    return this.telling === on ? this.channels.listen(on.channel, listener) : { send: () => false, stop: () => {} };
  }
  /** Bytes that were sent and haven't left this browser yet. */
  waiting(): number {
    return this.link.waiting();
  }

  // ---- loading the page anew

  /** Whoever holds something that would be lost with the page says so: typed text, a form. */
  holdsUnsent(holds: () => boolean): () => void {
    return added(this.unsents, holds);
  }
  /** Whether anything would be lost with the page: something typed, or a command that hasn't ended. */
  hasUnsent(): boolean {
    return this.requests.size > 0 || [...this.unsents].some((holds) => holds());
  }
  /** Loads the page anew, whatever is unsent. It is the user who says so. */
  reload(): void {
    this.dispose();
    this.world.reload();
  }
  /** The core refuses the link, and nothing that was asked: what is open goes on with the next `start`. */
  private otherBuild(refusal: Refusal): void {
    if (!this.hasUnsent() && !this.world.wasReloaded() && this.world.setReloaded(true)) return this.reload();
    this.link.stop(refusal);
  }

  // ---- the link

  private welcome(welcome: Welcome): void {
    this.world.setReloaded(false);
    const { version } = welcome.core;
    this.version ??= { is: version };
    const otherVersion = this.version.is !== version;
    if (otherVersion && !this.hasUnsent()) return this.reload();
    this.shown.setState({ welcome, otherVersion });
    this.awaiting = false;
    this.askForAll();
    this.requests.welcome(welcome);
  }
  private lost(): void {
    // (what is shown stays, and says nothing of what the next link's answers need)
    this.replica = NOTHING;
    this.large = null;
    this.telling = null;
    this.channels.lost();
    this.requests.lost();
  }
  /** The pairing is gone, and all that was shown to it. (The page is still the one that it was: `version` stays.) */
  private forget(): void {
    this.requests.giveUp();
    this.shown.setState(EMPTY);
  }

  private message(message: CoreMessage): void {
    switch (message.type) {
      case "view.full":
        return this.whole(full(this.shown.getState().views, message));
      case "view.large":
        return this.takeLarge(message);
      case "view.delta":
        return this.moved(delta(this.replica, message));
      case "result":
      case "finished":
        if (!this.requests.heard(message)) this.link.broken("An answer of Deckhand's is missing, or is to nothing that was asked.");
        return;
      case "pong":
        if (!this.requests.proves(message.n)) this.link.broken("Deckhand lost something that this page asked.");
        return;
      case "call":
        // The core waits for an answer. Nothing it asks of a client is for a browser.
        this.link.send(writeMessage({ type: "answer", call: message.call, answer: { end: "refused", refusal: { code: "unsupported", message: "A browser can't do that." } } }));
        return;
    }
    this.telling = message;
    try {
      // (one of a later build has no listener)
      for (const listener of [...(this.listeners.get(message.type) ?? [])]) listener(message as never);
    } finally {
      this.telling = null;
    }
  }

  /** What a new answer announces comes right behind it. So it is taken in at once, however long the answer waits for its
   *  view. (What came over an earlier link went with it: `payload` says so.) */
  private expect(command: CommandName, reply: unknown): void {
    const large: { readonly [field: string]: number } | undefined = LARGE[command as WithLarge];
    for (const [field, max] of Object.entries(large ?? {})) {
      const of = (reply as { readonly [field: string]: Streamed | undefined })[field];
      if (of) this.payloads.set(of, new Promise((done) => this.channels.receive(of, max, done)));
    }
  }

  // ---- the views

  private askForAll(): void {
    if (this.awaiting) return this.link.broken("Deckhand's views can't be read.");
    this.awaiting = true;
    this.link.send(writeMessage({ type: "view.subscribe", views: this.wanted.map((view) => ({ kind: "view", view })) }));
  }
  private takeLarge(message: ViewLarge): void {
    this.large = message;
    this.channels.receive(message.views, VIEWS_BYTES_MAX, (payload) => {
      if (this.large !== message) return;
      this.large = null;
      const views = payload.end === "whole" ? read(payload.bytes) : null;
      if (views) this.whole(full(this.shown.getState().views, { at: message.at, views }));
      else if (payload.end === "whole" || payload.why !== "link") this.outOfStep();
    });
  }
  private whole(replica: Replica): void {
    this.awaiting = false;
    this.large = null;
    this.show(replica);
    if (this.link.live()) for (const listener of [...this.onLives]) listener();
  }
  private moved(replica: Replica): void {
    if (this.awaiting) return;
    if (!replica.at) return this.outOfStep();
    this.show(replica);
  }
  /** The views, and with them the answers that waited for them. */
  private show(replica: Replica): void {
    this.replica = replica;
    const end = this.requests.covered();
    this.publish(replica.views);
    end();
  }
  private publish(views: Views): void {
    this.shown.setState(({ open }) => ({ views, open: this.requests.open(open, views.confirmations) }));
  }
  private outOfStep(): void {
    this.replica = NOTHING;
    this.link.stale();
    this.askForAll();
  }
}

/** Whether this browser may run the command now: the core takes it, and what is selected allows it. */
export function can({ link, welcome, views }: Shown, command: CommandName): boolean {
  return link.is === "live" && welcome !== null && welcome.commands.includes(command) && (views.actions?.can.includes(command) ?? true);
}

function read(bytes: Uint8Array): Views | null {
  try {
    return JSON.parse(textOf(bytes));
  } catch {
    return null;
  }
}
const didNothing = (why: NotRun): Promise<{ readonly end: "not_run"; readonly why: NotRun }> => Promise.resolve({ end: "not_run", why });
function added<T>(all: Set<T>, one: T): () => void {
  all.add(one);
  return () => void all.delete(one);
}
