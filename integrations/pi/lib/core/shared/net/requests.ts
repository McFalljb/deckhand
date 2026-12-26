// Made by scripts/share-link.mjs from web/src/net/requests.ts. Don't edit: change it there, and run the script.

// The commands this page sent: one record for each, in one table, from when it is sent until its promise is kept. All else
// is read from it: what a screen sees, what waits for its view, and what the core is being asked about.
//
// A lost link ends none. On the next one the core sends again what it had answered, and is asked about the rest
// (`request.outcome`). Only what it says never ran is sent again, under the same id, so nothing is ever done twice. What
// nobody can tell is `unknown`, and stays that.

import type { AskId, ClientRun, Command, CommandName, Commands, Final, Finished, Refusal, RequestId, RequestOutcomeReply, ResultMessage, ViewRev, Views, Welcome } from "./protocol.ts";

/** Why a command did nothing, though the core refused nothing: there was no link with the views, the core doesn't take it
 *  from this browser, it is too large for a message, the link it was only for went, or what it was about has changed or
 *  was decided already. */
export type NotRun = "offline" | "not_allowed" | "too_large" | "link_lost" | "changed";

/** How a command ended. Exactly one of these for each, however long it takes. */
export type Ended<C extends CommandName = CommandName> =
  | { readonly end: "ok"; readonly reply: Commands[C]["reply"] }
  /** It is done, by this or before it, and there is no answer to it: ask for what you need. */
  | { readonly end: "done" }
  /** Go by its code. Its words can say no more than that it was refused, and `lift` can be missing. */
  | { readonly end: "refused"; readonly refusal: Refusal }
  /** It did nothing, and never will. */
  | { readonly end: "not_run"; readonly why: NotRun }
  /** It may have been done, all or in part. Show that, and never send it again by yourself. */
  | { readonly end: "unknown"; readonly refusal?: Refusal };

/**
 * A command that hasn't ended. `sent`: the core hasn't said yet that it has it. `pending`: it has. `asks_user`: the user is
 * asked before it, and `ask` is the row of that question in the confirmations.
 */
export interface Open {
  readonly id: RequestId;
  readonly command: CommandName;
  readonly state: "sent" | "pending" | "asks_user";
  readonly ask?: AskId;
}

/** What the requests need of the link and the views. */
export interface Around {
  /** 16 digits 0-9 a-f, at random: this run of the page, for the ids. */
  newRun(): string;
  /** `false`: there is no link, and nothing was sent. */
  send(message: Uint8Array): boolean;
  /** `null`: it is larger than the core takes. */
  encode(message: object): Uint8Array | null;
  covers(needed: ViewRev): boolean;
  /** A new answer came, and what it announces comes over this link. It may still have to wait for its view. */
  answered(command: CommandName, reply: unknown): void;
  /** The table is another one now. */
  moved(): void;
}

interface Asked {
  readonly id: RequestId;
  readonly command: Command;
  readonly message: Uint8Array;
  /** Only for the link it was sent on. */
  readonly once: boolean;
  readonly end: (ended: Ended) => void;
  /** The core said that it has it. */
  isKnown: boolean;
  /** The question that it put to the user before it. The rows of the confirmations say whether that still waits. */
  ask: AskId | null;
  /** What was sent of it on this link has no answer yet, not even a first one. It was the so-many-th request there. */
  awaits: number | null;
  /** Its link went before its answer came. `question`: the request by which the core is asked about it, on this link. */
  doubt: { readonly question: RequestId | null } | null;
  /** Its answer. It is given out when its view is here. `needs`: `null` if it came over an earlier link, for then the first
   *  views of the next one show it, whatever their number (promise 9). */
  answer: { readonly ended: Ended; readonly needs: ViewRev | null } | null;
  /** As a screen saw it last. */
  shown: Open;
}

export class Requests {
  private table = new Map<RequestId, Asked>();
  private run: string;
  private epoch = "";
  private last = 0;
  /** How many requests and pings this link was sent. */
  private sent = 0;
  /** The serial of the last answer that is here, with none missing before it. */
  private have = 0;
  /** The serial that the core was told. */
  private told = 0;
  /** Up to this serial the answers come again on this link, and their streams don't. */
  private again = 0;
  private readonly around: Around;

  constructor(around: Around) {
    this.around = around;
    this.run = around.newRun();
  }

  // ---- what is read from the table

  get size(): number {
    return this.table.size;
  }
  /** For the screens. `before`: what they were given last. It is the same object while nothing of it is another. */
  open(before: ReadonlyMap<RequestId, Open>, asks: Views["confirmations"]): ReadonlyMap<RequestId, Open> {
    const now = new Map<RequestId, Open>();
    for (const it of this.table.values()) {
      const ask = it.ask !== null && asks?.[it.ask] ? it.ask : undefined;
      const state = ask !== undefined ? "asks_user" : it.isKnown ? "pending" : "sent";
      if (it.shown.state !== state || it.shown.ask !== ask) it.shown = { id: it.id, command: it.command.type, state, ...(ask && { ask }) };
      now.set(it.id, it.shown);
    }
    return now.size === before.size && [...now].every(([id, it]) => before.get(id) === it) ? before : now;
  }

  /** Whether a yes or a no to this question was sent and hasn't ended. */
  isDecided(ask: AskId): boolean {
    return [...this.table.values()].some(({ command }) => (command.type === "confirm.accept" || command.type === "confirm.cancel") && command.ask === ask);
  }
  /** Whether something was sent to which the core has said nothing yet. */
  get isWaiting(): boolean {
    return [...this.table.values()].some((it) => it.awaits !== null);
  }
  /** The number of a ping, in one row with the requests of this link: what its pong proves. */
  mark(): number {
    return ++this.sent;
  }
  /** The core answers in order. So a pong comes after the first answer to all that was sent before its ping. `false`: one
   *  is missing, and it would never come. */
  proves(mark: number): boolean {
    return [...this.table.values()].every((it) => it.awaits === null || it.awaits > mark);
  }

  // ---- sending

  /** `once`: only on this link, never again on another. */
  send(command: Command, once: boolean): Promise<Ended> {
    const id = this.nextId();
    const message = this.around.encode({ type: "command", id, command });
    if (!message) return Promise.resolve({ end: "not_run", why: "too_large" });
    if (!this.around.send(message)) return Promise.resolve({ end: "not_run", why: "offline" });
    return new Promise((end) => {
      this.table.set(id, { id, command, message, once, end, isKnown: false, ask: null, awaits: ++this.sent, doubt: null, answer: null, shown: { id, command: command.type, state: "sent" } });
      this.around.moved();
    });
  }
  private tell(message: object): boolean {
    const bytes = this.around.encode(message);
    return bytes !== null && this.around.send(bytes);
  }
  private nextId(): RequestId {
    return `req_${this.epoch}_${this.run}_${++this.last}`;
  }

  // ---- links

  /** For the hello. Not always the last answer that is here: see `acknowledge`. */
  inHello(): ClientRun {
    return { id: this.run, received: this.told };
  }
  lost(): void {
    this.sent = 0;
    for (const it of this.table.values()) {
      it.awaits = null;
      if (it.answer) it.answer = { ended: it.answer.ended, needs: null };
      else it.doubt = { question: null };
    }
  }
  /** What the core had answered comes again right after this. */
  welcome(welcome: Welcome): void {
    this.epoch = welcome.store_epoch;
    const { again } = welcome;
    // The core says from where it counts, and nobody else. Less than it was told: it counts anew. More: those between are
    // gone, and it is asked what became of their requests. (What is here already and comes again changes nothing.)
    this.have = this.told = again?.after ?? 0;
    this.again = again?.up_to ?? 0;
    for (const it of this.table.values()) {
      if (!it.doubt) continue;
      const question = this.nextId();
      [it.doubt, it.awaits] = [{ question }, ++this.sent];
      this.tell({ type: "command", id: question, command: { type: "request.outcome", request: it.id } });
    }
  }
  /** This run of the page is over: the pairing ended, the page does, or the run is somebody else's. Nobody can be asked any
   *  more, and an answer that is here may never get its view. It is still the truth, so it is given out as it is. Of the
   *  others nobody knows. */
  giveUp(): void {
    const all = [...this.table.values()];
    this.table = new Map();
    this.run = this.around.newRun();
    this.last = this.have = this.told = this.again = 0;
    if (all.length) this.around.moved();
    for (const it of all) it.end(it.answer?.ended ?? { end: "unknown" });
  }

  // ---- answers

  /** `false`: it isn't the next one, or is to nothing that this page sent. It wasn't taken, and the link has to begin
   *  anew. */
  heard(message: ResultMessage | Finished): boolean {
    if (message.serial !== this.have + 1 || !this.wasSent(message.id)) return false;
    this.have = message.serial;
    const final = "answer" in message ? message.answer : message.result.state === "final" ? message.result.answer : null;
    const it = this.table.get(message.id);
    if (it) this.said(it, message, final);
    else if (final) {
      for (const it of this.table.values()) if (it.doubt?.question === message.id) this.became(it, final, message.needs);
    }
    this.acknowledge();
    return true;
  }
  private wasSent(id: RequestId): boolean {
    const [, , run, number] = id.split("_");
    return run === this.run && Number(number) <= this.last;
  }
  private said(it: Asked, message: ResultMessage | Finished, final: Final | null): void {
    if (it.answer) return;
    if (final?.end === "ok" && message.serial > this.again) this.around.answered(it.command.type, final.reply);
    if (final) return this.answer(it, endedBy(final), message.needs);
    if ("result" in message && message.result.state === "needs_confirmation") it.ask = message.result.ask;
    this.has(it);
  }
  private has(it: Asked): void {
    [it.isKnown, it.doubt, it.awaits] = [true, null, null];
    this.around.moved();
  }
  /** What the core says became of a request whose link went. */
  private became(it: Asked, final: Final, needs: ViewRev): void {
    const outcome: RequestOutcomeReply = final.end === "ok" ? (final.reply as RequestOutcomeReply) : { state: "unknown" };
    switch (outcome.state) {
      case "running":
        return this.has(it);
      case "done":
        return this.answer(it, outcome.answer.reply === undefined ? { end: "done" } : { end: "ok", reply: outcome.answer.reply }, needs);
      case "refused":
        return this.answer(it, endedBy({ end: "refused", refusal: outcome.refusal }), needs);
      case "not_run":
        if (it.once) return this.answer(it, { end: "not_run", why: "link_lost" }, needs);
        [it.isKnown, it.ask, it.awaits] = [false, null, ++this.sent];
        it.doubt = { question: null }; // until it is answered itself
        this.around.send(it.message);
        return this.around.moved();
      default:
        return this.answer(it, { end: "unknown" }, needs);
    }
  }
  private answer(it: Asked, ended: Ended, needs: ViewRev): void {
    [it.isKnown, it.doubt, it.awaits, it.answer] = [true, null, null, { ended, needs }];
    const isShown = this.around.covers(needs);
    if (isShown) this.table.delete(it.id);
    this.around.moved();
    if (isShown) it.end(ended);
  }
  /** Another view is here. It takes out the requests whose answer waited for it. Whoever calls this shows the view, and
   *  then ends them. */
  covered(): () => void {
    const ready = [...this.table.values()].filter(({ answer }) => answer && (answer.needs === null || this.around.covers(answer.needs)));
    for (const it of ready) this.table.delete(it.id);
    return () => ready.forEach((it) => it.end(it.answer!.ended));
  }

  /**
   * Tells the core which answers it needn't keep. With them it forgets which earlier numbers it never saw: it would call
   * those `unknown`, not `not_run`. So it isn't told while a request may still have to be sent again.
   */
  private acknowledge(): void {
    if (this.told === this.have || [...this.table.values()].some((it) => it.doubt)) return;
    if (this.tell({ type: "received", serial: this.have })) this.told = this.have;
  }
}

/** Two of the core's refusals aren't any: there was nothing left to do, or nobody can tell (promise 3). */
function endedBy(final: Final): Ended {
  if (final.end === "ok") return { end: "ok", reply: final.reply as Commands[CommandName]["reply"] };
  const { refusal } = final;
  if (refusal.code === "already_done") return { end: "done" };
  return refusal.code === "interrupted" ? { end: "unknown", refusal } : { end: "refused", refusal };
}
