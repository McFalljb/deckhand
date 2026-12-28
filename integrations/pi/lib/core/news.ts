// What the agent is told: how far it was shown it, in one place, whichever way it comes: as a notice, with the answer to a `wait`,
// or with a turn that begins.
//
// **Shown is what stood in what went to the model,** and not what was handed to Pi. So each time that news is handed out it gets a
// number, a `way`. Whoever puts a message together for the model asks `shows(way)` which pieces to put in, and what it is told
// then counts as shown. The same piece can go two ways, and the first that gets there has it: the other is told to leave it out.
// A way that never gets there shows nothing, and its news is handed out again.

import type { Count, News as Piece } from "./shared/net/protocol.ts";

/** Pieces that were handed out, and the number to ask `shows` with. */
export interface Way {
	readonly way: number;
	readonly news: readonly Piece[];
}
/** So many ways are remembered. Of older ones their messages say themselves what was in them. */
const WAYS_MAX = 1000;
export type Delivery = { generation: string; id?: string };

export class News {
	/** All up to this one was shown, or is gone. */
	upto: Count = 0;
	/** What wasn't shown yet. */
	private held = new Map<Count, Piece>();
	/** Shown, while one before it isn't. */
	private readonly above = new Set<Count>();
	/** What was handed out. `got`: what its message had to show, once somebody asked. */
	private readonly ways = new Map<number, { readonly news: readonly Piece[]; got: readonly Count[] | null; delivery?: Delivery }>();
	/** Handed out before, and it didn't get there. The user can have stopped that turn, so these alone begin no other. */
	private readonly rests = new Set<Count>();
	private last = 0;
	/** Tells the core that all up to this one was shown. */
	private readonly seen: (upto: Count) => void;
	constructor(seen: News["seen"]) { this.seen = seen; }

	/** Takes in what the core gives, and gives back what of it wasn't shown yet. (If it gives what was, it hasn't heard that.) */
	came(news: readonly Piece[]): Piece[] {
		if (news.some(({ seq }) => seq <= this.upto)) this.seen(this.upto);
		const fresh = news.filter(({ seq }) => seq > this.upto && !this.above.has(seq));
		for (const piece of fresh) this.held.set(piece.seq, piece);
		return fresh;
	}
	linked(): void { if (this.upto) this.seen(this.upto); }
	/** Another conversation runs. What the one before wasn't told isn't for this one. */
	anew(): void {
		for (const all of [this.held, this.above, this.rests]) all.clear();
		this.begins();
	}

	/** Hands these out, or all that wasn't shown yet. */
	goes(news: readonly Piece[] = [...this.held.values()].sort((one, other) => one.seq - other.seq)): Way {
		this.ways.set(++this.last, { news, got: null });
		if (this.ways.size > WAYS_MAX) this.ways.delete(([...this.ways].find(([, it]) => it.got) ?? [...this.ways][0])[0]);
		return { way: this.last, news };
	}
	/** The delivery marker travels in Pi's transcript. Keep its evidence with the bounded
	 * way, so a cancelled copy still in that transcript is filtered even after reload. */
	delivery(way: number, marker?: Delivery): (Way & Delivery) | null {
		const it = this.ways.get(way);
		if (it && marker) it.delivery ??= marker;
		return it?.delivery ? { way, news: it.news, ...it.delivery } : null;
	}
	/** What nobody takes there now. Empty if it is worth no turn: all of it was tried before. `again`: that doesn't matter. */
	loose(again: boolean): Piece[] {
		const goes = new Set([...this.ways.values()].flatMap((it) => (it.got ? [] : it.news.map(({ seq }) => seq))));
		const loose = [...this.held.values()].filter(({ seq }) => !goes.has(seq)).sort((one, other) => one.seq - other.seq);
		return again || loose.some(({ seq }) => !this.rests.has(seq) && !this.held.get(seq)?.quiet) ? loose : [];
	}
	/** Its message goes to the model now. Which of its pieces belong in it: the same each time that this is asked. `null`: nobody
	 *  remembers this way. */
	shows(way: number): readonly Count[] | null {
		const it = this.ways.get(way);
		if (!it || it.got) return it?.got ?? null;
		it.got = it.news.filter(({ seq, news }) => {
			const latest = this.held.get(seq)?.news;
			if (news?.kind === "action_item" && latest?.kind === "action_item" && JSON.stringify(news.item) !== JSON.stringify(latest.item)) return false;
			return this.held.delete(seq);
		}).map(({ seq }) => seq);
		for (const seq of it.got) this.above.add(seq), this.rests.delete(seq);
		// (it can only be said of all up to one)
		const next = Math.min(...this.held.keys()), upto = Math.max(this.upto, ...[...this.above].filter((seq) => seq < next));
		if (upto > this.upto) {
			this.upto = upto;
			for (const seq of this.above) if (seq <= upto) this.above.delete(seq);
			this.seen(upto);
		}
		return it.got;
	}
	/** Its message never gets to the model. A stalled notice can still wake Pi; Esc cannot. */
	fails(way: number, retry = false): void {
		const it = this.ways.get(way);
		if (!retry && it && !it.got) for (const { seq } of it.news) if (this.held.has(seq)) this.rests.add(seq);
		if (it) it.got ??= [];
	}
	/** Whoever took any of it there is gone, and their messages with them. */
	begins(): void { for (const it of this.ways.values()) it.got ??= []; }
}
