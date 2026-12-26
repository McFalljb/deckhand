// What happened, for whoever listens: each event once and in its order, or it is said that some are missing. On a new link the
// core is asked for all since the last one, with a ping right behind the question. The core reads other clients' messages between
// the two, so what comes until the pong can be out of order: it is held by its place until then. (As `events.rs` in
// crates/deckhand-client.)

import type { ClientMessage, CoreMessage, EventPlace } from "./shared/net/protocol.ts";

export type Asks = Omit<Extract<ClientMessage, { type: "events.subscribe" }>, "type" | "since">;
type Event = Extract<CoreMessage, { type: "event" }>;
/** `missed`: something happened before the next event, and nobody can say what. How everything is now, `state.get` says. */
export type Hears = (heard: Event | "missed") => void;

/** So many are held at most, as many as the core keeps for whoever missed some. */
export const HELD_MAX = 1024;

export class Events {
	private asks: Asks | null = null;
	private hears: Hears = () => {};
	private last: EventPlace | null = null;
	private readonly held = new Map<number, Event>();
	/** The ping behind the last question. */
	private ping: number | null = null;
	/** Tells the core, and sends a ping behind it whose number it gives back. `null`: there is no link. */
	private readonly tell: (message: ClientMessage) => number | null;
	constructor(tell: Events["tell"]) {
		this.tell = tell;
	}

	/** In place of what was listened to before. `null`: to nothing any more. */
	listen(asks: Asks | null, hears: Hears = () => {}): void {
		if (!asks && !this.asks) return;
		[this.asks, this.hears, this.last] = [asks, hears, null];
		if (asks) return this.ask();
		this.held.clear();
		this.tell({ type: "events.unsubscribe" });
	}
	linked(): void {
		if (!this.asks) return;
		// (whether anything happened meanwhile, nobody can say)
		if (!this.last) this.hears("missed");
		this.ask();
	}
	private ask(): void {
		this.held.clear();
		this.ping = this.tell({ type: "events.subscribe", ...this.asks!, ...(this.last && { since: this.last }) });
	}

	came(event: Event): void {
		const { place } = event;
		if (!this.asks || this.isOld(place)) return;
		if (this.ping === null) return this.give(event);
		this.held.set(place.seq, event);
		if (this.held.size > HELD_MAX) this.missed({ ...place, seq: Math.max(...this.held.keys()) });
	}
	missed(to: EventPlace): void {
		if (!this.asks || this.isOld(to)) return;
		this.held.clear();
		this.last = to;
		this.hears("missed");
	}
	pong(n: number): void {
		if (this.ping !== n) return;
		this.ping = null;
		for (const event of [...this.held.values()].sort((one, other) => one.place.seq - other.place.seq)) this.give(event);
		this.held.clear();
	}
	private give(event: Event): void {
		if (this.isOld(event.place)) return;
		this.last = event.place;
		this.hears(event);
	}
	private isOld({ epoch, seq }: EventPlace): boolean {
		return this.last !== null && this.last.epoch === epoch && seq <= this.last.seq;
	}
}
