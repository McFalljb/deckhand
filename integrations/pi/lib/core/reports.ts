// What the extension saw, on its way to the core (`agent.report`). One report is under way at a time. What is seen meanwhile goes
// with the next one, and nothing is let go before the core has said that it has it: a result counts once its report was answered.
//
// On each link the first report begins with `now`: how everything was before the first fact that the core hasn't answered. Those
// facts follow it. So the core comes to what is so now by the same steps, and hears of an end with what came of it, and not only
// that something isn't there any more.
//
// A report is of one conversation. What is left of one that is over goes first, in a report of its own. A conversation is new to the
// core until it took a report that named it, and `resumed` is said only until then: said again, it begins the conversation again.

import type { AgentReport, Commands, ConversationFact, Fact, NowFact, Refusal } from "./shared/net/protocol.ts";
import type { Ended } from "./shared/net/requests.ts";

export type Reply = Commands["agent.report"]["reply"];
export type Now = Fact & { fact: "now" };

/** So much waits for a link at most. Then the oldest goes, first of what a later word replaces. */
export const FACTS_MAX = 500;
export const FACTS_BYTES_MAX = 4 << 20;
const REPLACED: readonly Fact["fact"][] = ["task_output", "todos", "todo", "context", "usage", "model"];

type Seen = { readonly fact: Fact; readonly bytes: number };
/** What was seen in one conversation and hasn't been answered. */
interface Chapter {
	of: ConversationFact;
	/** The core hasn't taken a report yet that named it. */
	isNew: boolean;
	seen: Seen[];
	/** The link on which it was said how everything is. */
	begunOn: number;
	/** Who waits for the answer to what is in it now. */
	asks: { readonly takesNews: boolean; readonly done: (reply: Reply | null) => void }[];
}

export interface Around {
	/** The number of the link that is up, or `null`. */
	link(): number | null;
	/** As `Pi.now`. `null`: nobody can say yet. */
	now(): readonly [Now, ...Fact[]] | null;
	send(report: AgentReport): Promise<Ended<"agent.report">>;
	/** Something was answered, or can't be told. `refusal`: the core took none of it. */
	moved(refusal?: Refusal): void;
	accepted?(reply: Reply, starts: boolean): void;
}

export class Reports {
	/** The last one is of the conversation that runs. */
	private chapters: Chapter[] = [];
	private isOpen = false;
	/** On this link nothing more is said: somebody else speaks for this agent, or what we say can't be read. */
	private quietOn: number | null = null;
	private readonly around: Around;
	constructor(around: Around) { this.around = around; }

	/** Another conversation runs from now on, or the same one goes on (`resumed`). Whether that is something else than before. */
	begins(of: ConversationFact): boolean {
		const now = this.chapters.at(-1);
		const isAnother = now?.of.conversation !== of.conversation || of.resumed !== undefined;
		if (now && !isAnother) [now.of, now.begunOn] = [{ ...now.of, ...of }, 0];
		else this.chapters.push({ of: { ...of }, isNew: true, seen: [], begunOn: 0, asks: [] });
		this.chapters = this.chapters.filter((it) => it.seen.length > 0 || it === this.chapters.at(-1) || (this.isOpen && it === this.chapters[0]));
		this.goes();
		return isAnother;
	}
	/** The core doesn't know yet of the conversation that runs. What it tells the agent until then was for the one before. */
	get isBeginning(): boolean { return this.chapters.at(-1)?.isNew === true; }

	/** `done`: hears what comes with the answer, or `null` if there is none. (Somebody has said by now which conversation runs.) */
	say(facts: readonly Fact[], takesNews: boolean, done: (reply: Reply | null) => void): void {
		const now = this.chapters.at(-1)!;
		now.seen.push(...facts.map((fact) => ({ fact, bytes: JSON.stringify(fact).length })));
		now.asks.push({ takesNews, done });
		this.makesRoom();
		this.goes();
	}
	private makesRoom(): void {
		const all = () => this.chapters.flatMap((it) => it.seen);
		for (let seen = all(); seen.length > FACTS_MAX || (seen.length > 1 && seen.reduce((sum, it) => sum + it.bytes, 0) > FACTS_BYTES_MAX); seen = all()) {
			const goes = seen.find((it) => REPLACED.includes(it.fact.fact)) ?? seen[0];
			for (const it of this.chapters) it.seen = it.seen.filter((other) => other !== goes);
		}
	}

	/** All that was seen was answered, and the core was told how everything is. */
	get isTold(): boolean { return !this.isOpen && this.chapters.every((it) => it.seen.length === 0 && it.begunOn === this.around.link()); }
	/** Whether waiting for that has any sense. */
	get isHopeless(): boolean { return this.chapters.length === 0 || (this.quietOn !== null && this.quietOn === this.around.link()); }

	/** Says what there is to say: once a link is up, something was seen, or somebody can say how everything is. */
	goes(): void {
		const link = this.around.link(), [chapter] = this.chapters;
		if (this.isOpen || link === null || link === this.quietOn || !chapter) return;
		const begins = chapter.begunOn !== link, seen = new Set(chapter.seen), { asks } = chapter;
		if (!begins && !seen.size && !asks.length) return;
		const isLast = this.chapters.length === 1, facts = [...seen].map((it) => it.fact);
		const now = isLast ? this.around.now() : ([{ fact: "now", turn: false, running: [], dialogs: [] }] as [Now]);
		if (!now) return;
		if (begins) facts.unshift({ ...before(now[0], facts), fact: "now" }, ...now.slice(1));
		[this.isOpen, chapter.asks, chapter.begunOn] = [true, [], link];
		const report: AgentReport = { facts, conversation: { ...chapter.of, ...(!chapter.isNew && { resumed: undefined }) }, ...(asks.some((it) => it.takesNews) && { takes_news: true }) };
		void this.around.send(report).then((ended) => {
			this.isOpen = false;
			this.ended(chapter, link, seen, ended);
			if (ended.end === "ok" && chapter === this.chapters.at(-1)) this.around.accepted?.(ended.reply, report.conversation?.resumed !== undefined || facts.some((it) => it.fact === "compacted"));
			for (const { done } of asks) done(ended.end === "ok" ? ended.reply : null);
			this.around.moved(ended.end === "refused" ? ended.refusal : undefined);
			this.goes();
		});
	}
	private ended(chapter: Chapter, link: number, seen: ReadonlySet<Seen>, ended: Ended<"agent.report">): void {
		const isRefused = ended.end === "refused" ? ended.refusal.code !== "not_now" : ended.end === "not_run" && ended.why === "too_large";
		// (it was read: whatever is wrong with these is wrong the next time, too)
		const isTaken = ended.end === "ok" || ended.end === "done";
		if (isTaken || isRefused) chapter.seen = chapter.seen.filter((it) => !seen.has(it));
		// (after `done` its answer is lost, and with it what a conversation is told at its beginning. That is rare, and to begin it once
		// more would cost it its news. Of a refused report the core took nothing, so the conversation is as new to it as before)
		if (isTaken) chapter.isNew = false;
		else {
			chapter.begunOn = 0;
			if (!(isRefused && seen.size > 0)) this.quietOn = link;
		}
		if (chapter !== this.chapters.at(-1) && !chapter.seen.length) this.chapters = this.chapters.filter((it) => it !== chapter);
	}
	/** Nobody will hear any of it. */
	drops(): void { for (const { done } of this.chapters.flatMap((it) => it.asks.splice(0))) done(null); }
}

/** How it was before these happened, if it is so now. What they say of themselves isn't in it. */
export function before(now: NowFact, facts: readonly Fact[]): NowFact {
	const turn = facts.find((it) => it.fact === "turn_began" || it.fact === "turn_ended");
	const named = new Set(now.running.map((it) => it.task)), running = [...now.running];
	for (const it of facts) {
		if (it.fact === "task_ended" && !named.has(it.task)) running.push({ task: it.task, kind: "command", title: it.task }); // (the core knows what it is: it was told so before)
		if (it.fact === "task_began" || it.fact === "task_ended") named.add(it.task);
	}
	return { turn: turn ? turn.fact === "turn_ended" : now.turn, running, dialogs: now.dialogs };
}
