// What the core asks of Pi (`call`): each is answered once, on the link that it came by, and while one is being done everything else
// goes on being read. A prompt has a number of its own (`GivePrompt.delivery`), so one that comes again isn't typed again.

import type { CallWhat, ErrorCode, Final, GivePrompt, Refusal, SetTitle, UsePanel } from "./shared/net/protocol.ts";

/** (A reload brings another copy of this file, whose `No` is another class.) */
const NO = Symbol.for("deckhand.core.no");
/** Thrown by whoever is asked to do something: nothing of it was done, and this is why. */
export class No extends Error {
	readonly [NO] = true;
	readonly refusal: Refusal;
	constructor(code: ErrorCode, message: string) {
		super(message);
		this.refusal = { code, message };
	}
}
/**
 * What this Pi can be asked. What isn't here is refused, and the hello doesn't promise it. **It throws `No` if it did nothing.**
 * With any other error nobody can tell, and a prompt isn't typed a second time. What it gives back is the reply.
 */
export interface Does {
	/** Types it, now or behind what runs. `steer`: into the turn that runs. It is done once Pi has it. */
	prompt?(it: GivePrompt): unknown;
	set_title?(it: SetTitle): unknown;
	/** Done once the extension that was loaded anew has said that it is there. */
	reload?(): unknown;
	interrupt?(): unknown;
	panel?(it: UsePanel): unknown;
}

/** So many wait at most until Pi is ready, those that are being done included. */
export const CALLS_MAX = 16;
/** So many numbers of prompts are remembered. */
const PROMPTS_MAX = 1000;

const no = (code: ErrorCode, message: string): Final => ({ end: "refused", refusal: { code, message } });
const NOBODY_KNOWS = no("interrupted", "Pi's extension was loaded anew, or failed, before this was over. Nobody can tell whether it was done.");

type Asked = { readonly link: number; readonly call: number; readonly what: CallWhat };

export class Calls {
	/** Whoever does it now, and what ends with them. `null`: nobody is ready. */
	private by: { readonly does: Does; readonly over: Promise<Final> } | null = null;
	private ends: () => void = () => {};
	private waits: Asked[] = [];
	private open = 0;
	/** Prompts by their number: how each ended, or will. One that was refused isn't here: it can be asked again. */
	private readonly prompts = new Map<number, Promise<Final>>();
	/** Up to this number some may be forgotten. */
	private forgotten = 0;
	/** Over this link, if it is still the one. */
	private readonly answer: (link: number, call: number, answer: Final) => void;
	constructor(answer: Calls["answer"]) { this.answer = answer; }

	/** Pi is ready for prompts. What has waited for that is done now, in its order. */
	begins(does: Does): void {
		this.by = { does, over: new Promise((done) => (this.ends = () => done(NOBODY_KNOWS))) };
		for (const asked of this.waits.splice(0)) void this.does(asked);
	}
	/** Whoever did it does nothing any more. What they were at is answered now, but for a reload: that is over once the next is there. */
	retires(): void {
		this.by = null;
		this.ends();
	}
	/** Nobody waits any more for what didn't begin. It isn't done: the core says of it that it wasn't, or asks again. */
	lost(): void { this.waits = []; }
	get isEmpty(): boolean { return this.open === 0; }

	came(asked: Asked): void {
		if (this.open + this.waits.length >= CALLS_MAX) return this.answer(asked.link, asked.call, no("busy", "Pi has too much to do that it was asked before."));
		if (this.by) void this.does(asked);
		else this.waits.push(asked);
	}
	private async does({ link, call, what }: Asked): Promise<void> {
		this.open++;
		const answer = await (what.do === "prompt" ? this.prompt(what) : this.asks(what));
		this.open--;
		this.answer(link, call, answer);
	}
	private async prompt(it: CallWhat & { do: "prompt" }): Promise<Final> {
		const { delivery } = it, before = this.prompts.get(delivery);
		if (before) {
			const how = await before;
			return how.end === "ok" ? no("already_done", "This prompt was given before.") : how;
		}
		if (delivery <= this.forgotten) return NOBODY_KNOWS;
		const how = this.asks(it);
		this.prompts.set(delivery, how);
		if (this.prompts.size > PROMPTS_MAX) this.prompts.delete((this.forgotten = Math.min(...this.prompts.keys())));
		const ended = await how;
		if (ended.end === "refused" && ended !== NOBODY_KNOWS) this.prompts.delete(delivery);
		return ended;
	}
	private async asks(what: CallWhat): Promise<Final> {
		const { does, over } = this.by!, how = (does as { [what: string]: ((it: CallWhat) => unknown) | undefined })[what.do];
		if (!how) return no("unsupported", "This Pi can't do that.");
		// (it begins at once, so nothing comes between two that were asked one after the other)
		const done = (async () => how.call(does, what))().then(
			(reply): Final => ({ end: "ok", reply: (reply ?? {}) as Extract<Final, { end: "ok" }>["reply"] }),
			(why): Final => ((why as No | undefined)?.[NO] ? { end: "refused", refusal: (why as No).refusal } : NOBODY_KNOWS),
		);
		return what.do === "reload" ? done : Promise.race([done, over]);
	}
}
