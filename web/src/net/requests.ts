// The commands this page sent, one record for each, from when it is sent until it has ended once. A lost link ends none:
// on the next one the core sends again what it had answered, and is asked about the rest (`request.outcome`). Only what
// it says never ran is sent again, under the same id, so nothing is ever done twice. What nobody can tell is `unknown`,
// and stays that.

import { type AskId, type Command, type CommandName, type Commands, type ErrorCode, type Final, type Finished, type Refusal, type RequestId, type RequestOutcomeReply, type ResultMessage, type Resume, type ViewRev, type Welcome } from "./protocol.ts";

/** Why a command did nothing, though the core refused nothing: there was no link with the views, the core doesn't take it
 *  from this browser, it is too large for a message, the link it was only for went, or what it was about has changed. */
export type NotRun = "offline" | "not_allowed" | "too_large" | "link_lost" | "changed";

/** How a command ended. Exactly one of these for each, however long it takes. */
export type Ended<C extends CommandName = CommandName> =
  | { readonly end: "ok"; readonly reply: Commands[C]["reply"] }
  /** It was done, and the core didn't keep its answer: ask for what you need. */
  | { readonly end: "done" }
  | { readonly end: "refused"; readonly refusal: Refusal }
  /** It did nothing, and never will. */
  | { readonly end: "not_run"; readonly why: NotRun }
  /** It may have been done, all or in part. Show that, and never send it again by yourself. */
  | { readonly end: "unknown"; readonly refusal?: Refusal };

/** A command that hasn't ended. `sent`: the core hasn't said yet that it has it. `asks_user`: `ask` is its row in the confirmations. */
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
  /** An answer came, on the link that brings what it announces. It may still have to wait for its view. */
  answered(command: CommandName, reply: unknown): void;
  /** `open` is another one now. */
  moved(): void;
}

interface Asked {
  open: Open;
  readonly message: Uint8Array;
  /** Only for the link it was sent on. */
  readonly once: boolean;
  /** Its link went, and the core hasn't said since that it has it. */
  inDoubt: boolean;
  /** Here, but the view it speaks of may not be. */
  answer: { readonly ended: Ended; readonly needs: ViewRev } | null;
  readonly end: (ended: Ended) => void;
}

export class Requests {
  private readonly asked = new Map<RequestId, Asked>();
  /** What the core is being asked about, by the id of the question. A question is of one link. */
  private readonly questions = new Map<RequestId, RequestId>();
  /** Answers that wait for their view, in the order they came. */
  private waiting: Asked[] = [];
  private run: string;
  private epoch = "";
  private last = 0;
  /** The serial of the last answer that is here, with none missing before it. */
  private have = 0;
  /** The serial that the core was told. */
  private told = 0;
  private readonly around: Around;

  constructor(around: Around) {
    this.around = around;
    this.run = around.newRun();
  }

  open(): ReadonlyMap<RequestId, Open> {
    return new Map([...this.asked].map(([id, it]) => [id, it.open]));
  }

  /** `once`: only on this link, never again on another. */
  send(command: Command, once: boolean): Promise<Ended> {
    const id = this.nextId();
    const message = this.around.encode({ type: "command", id, command });
    if (!message) return Promise.resolve({ end: "not_run", why: "too_large" });
    if (!this.around.send(message)) return Promise.resolve({ end: "not_run", why: "offline" });
    return new Promise((end) => {
      this.asked.set(id, { open: { id, command: command.type, state: "sent" }, message, once, inDoubt: false, answer: null, end });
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
  resume(): Resume {
    return { run: this.run, received: this.told };
  }
  lost(): void {
    this.questions.clear();
    for (const it of this.asked.values()) if (!it.answer) it.inDoubt = true;
  }
  /** What the core had answered comes again right after this. */
  welcome(welcome: Welcome): void {
    this.epoch = welcome.store_epoch;
    // Without `answers_from` the core has nothing of this page any more, and counts its answers from 1. With a later one
    // than ours, those between are gone. Either way it is asked what became of the requests.
    this.have = welcome.answers_from === undefined ? 0 : Math.max(this.have, welcome.answers_from);
    if (welcome.answers_from === undefined) this.told = 0;
    for (const it of this.asked.values()) {
      if (!it.inDoubt) continue;
      const id = this.nextId();
      this.questions.set(id, it.open.id);
      this.tell({ type: "command", id, command: { type: "request.outcome", request: it.open.id } });
    }
  }
  /** Nobody can be asked any more: this browser isn't paired, or as another one. */
  giveUp(): void {
    const all = [...this.asked.values()];
    this.asked.clear();
    this.questions.clear();
    this.waiting = [];
    this.run = this.around.newRun();
    this.last = this.have = this.told = 0;
    for (const it of all) it.end(it.answer?.ended ?? { end: "unknown" });
    if (all.length) this.around.moved();
  }

  // ---- answers

  /** `false`: an answer before this one is missing. Nothing was taken, and the link has to begin anew. */
  heard(message: ResultMessage | Finished): boolean {
    if (message.serial <= this.have) return true; // it came again
    if (message.serial !== this.have + 1) return false;
    this.have = message.serial;
    const final = "answer" in message ? message.answer : message.result.state === "final" ? message.result.answer : null;
    const about = this.questions.get(message.id), it = this.asked.get(about ?? message.id);
    if (about === undefined) this.said(it, message, final);
    else if (final) {
      this.questions.delete(message.id);
      this.became(it, final, message.needs);
    }
    this.acknowledge();
    return true;
  }
  private said(it: Asked | undefined, message: ResultMessage | Finished, final: Final | null): void {
    if (!it || it.answer) return;
    if (final?.end === "ok") this.around.answered(it.open.command, final.reply);
    if (final) return this.answer(it, endedBy(final), message.needs);
    const said = "result" in message && message.result.state === "needs_confirmation" ? { state: "asks_user", ask: message.result.ask } as const : { state: "pending" } as const;
    this.has(it, said);
  }
  private has(it: Asked, said: Pick<Open, "state" | "ask">): void {
    it.inDoubt = false;
    const { id, command } = it.open;
    it.open = { id, command, ...said };
    this.around.moved();
  }
  /** What the core says became of a request whose link went. */
  private became(it: Asked | undefined, final: Final, needs: ViewRev): void {
    if (!it?.inDoubt) return; // its own answer came first
    const outcome: RequestOutcomeReply = final.end === "ok" ? (final.reply as RequestOutcomeReply) : { state: "unknown" };
    switch (outcome.state) {
      case "running":
        return this.has(it, it.open.state === "sent" ? { state: "pending" } : it.open);
      case "done":
        return this.answer(it, outcome.answer.reply === undefined ? { end: "done" } : { end: "ok", reply: outcome.answer.reply }, needs);
      case "refused":
        return this.answer(it, endedBy({ end: "refused", refusal: outcome.refusal }), needs);
      case "not_run":
        if (it.once) return this.answer(it, { end: "not_run", why: "link_lost" }, needs);
        this.has(it, { state: "sent" });
        it.inDoubt = true; // until it is answered itself
        this.around.send(it.message);
        return;
      default:
        return this.answer(it, { end: "unknown" }, needs);
    }
  }
  private answer(it: Asked, ended: Ended, needs: ViewRev): void {
    it.inDoubt = false;
    it.answer = { ended, needs };
    this.waiting.push(it);
    this.viewed(false);
  }

  /** Gives out the answers whose view is shown. `all`: a whole view is, the first of its link: every answer so far is older. */
  viewed(all: boolean): void {
    const ready = this.waiting.filter((it) => all || this.around.covers(it.answer!.needs));
    if (!ready.length) return;
    this.waiting = this.waiting.filter((it) => !ready.includes(it));
    for (const it of ready) this.asked.delete(it.open.id);
    this.around.moved();
    for (const it of ready) it.end(it.answer!.ended);
  }

  /**
   * Tells the core which answers it needn't keep. With them it forgets which earlier numbers it never saw: it would call
   * those `unknown`, not `not_run`. So it isn't told while a request may still have to be sent again.
   */
  private acknowledge(): void {
    if (this.told === this.have || [...this.asked.values()].some((it) => it.inDoubt)) return;
    if (this.tell({ type: "received", serial: this.have })) this.told = this.have;
  }
}

const NOBODY_KNOWS: ErrorCode = "interrupted";
function endedBy(final: Final): Ended {
  if (final.end === "ok") return { end: "ok", reply: final.reply as Commands[CommandName]["reply"] };
  return final.refusal.code === NOBODY_KNOWS ? { end: "unknown", refusal: final.refusal } : { end: "refused", refusal: final.refusal };
}
