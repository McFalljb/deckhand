// Deckhand's part in Pi, and its one door to the core: one `Agent` for each agent, for as long as this program runs. It has the
// link, the requests, the reports, the news and what the core asks. What is Pi's own (`Pi`: its callbacks, its tools) comes with
// each loading of the extension and goes with it, and whatever that one still says of its agent then does nothing (`Loaded`).
//
//   const agent = agentOf("tab", { socket, token, pid });   // once. An extension that is loaded anew says `agentOf("tab")`
//   const deckhand = agent.loads(pi);                       // each time. Then `registered`, once all start handlers are through,
//   deckhand.ready({ conversation, resumed });              // and this, when Pi takes prompts. Before the program ends: `agent.ends()`
// Nothing here knows of a terminal, or thinks that Pi stays when its turn is over.

import { Calls, type Does } from "./calls.ts";
import { Events, type Asks, type Hears } from "./events.ts";
import { News, type Way, type Delivery } from "./news.ts";
import { Reports, type Now, type Reply } from "./reports.ts";
import { writeFrame, writeMessage, writeRequest } from "./shared/net/frames.ts";
import { Link, type LinkState } from "./shared/net/link.ts";
import { DOC_BYTES_MAX, type ClientMessage, type Command, type CommandName, type Commands, type ConversationFact, type CoreMessage, type Count, type Fact, type Integration, type IntegrationAbility, type News as Piece, type Refusal, type RequestId, type Streamed, type Welcome } from "./shared/net/protocol.ts";
import { Requests, type Ended } from "./shared/net/requests.ts";
import { Channels, type Payload } from "./shared/net/streams.ts";
import { unixSocket, type Place } from "./socket.ts";

/** What the agent needs of Pi as it is loaded now, beside what the core can ask (`Does`). The hello promises what is here. */
export interface Pi extends Does {
	/** Everything as it is at this moment: `now` first, and then what else the core has to know, like the model and the todos. */
	now(): readonly [Now, ...Fact[]];
	/** Brings this to the model in a message of its own, which begins a turn if none runs. `shows` says what then stands in it. */
	notice?(news: Way): void;
	/** A `notice` while a turn runs goes into that turn, and not behind it. */
	readonly steers?: true;
	/** Prompts can have pictures. */
	readonly takesImages?: true;
	/** The link is up, or gone, or the core offers something else. */
	changed?(link: LinkState, welcome: Welcome | null): void;
	/** The core wouldn't take a report. */
	refused?(refusal: Refusal): void;
	retired?(): void;
}
/** One of Deckhand's tools. It is on while the core offers one of these commands, or always if it needs none. */
export type Tool = { readonly name: string; readonly commands?: readonly CommandName[] };
export interface Registry {
	/** Whether the tool that has this name now is the one that Deckhand registered. */
	isOurs(name: string): boolean;
	active(): readonly string[];
	activate(names: string[]): void;
}
/** `ms`: so long it may take, all in all: also until a link is there, and until a lost one is back. */
export type RunOptions = { readonly ms?: number; readonly signal?: AbortSignal };

/** What each loading of the extension has of its agent. Once another is there it does nothing any more, and gives back these. */
export type Loaded = Pick<Agent, "offer" | "current" | "retires" | "registered" | "ready" | "conversation" | "switches" | "report" | "run" | "wait" | "payload" | "listen" | "delivery" | "shows" | "fails" | "offers">;
const NOT_LOADED = { end: "not_run", why: "changed" } as const;
const INSTEAD: { readonly [F in keyof Loaded]: unknown } = {
	offer: Promise.resolve(null), current: false, retires: undefined, registered: undefined, ready: undefined, conversation: undefined, switches: undefined, listen: undefined, fails: undefined, offers: undefined, delivery: null, shows: [],
	report: Promise.resolve({ reply: null, news: null }), run: Promise.resolve(NOT_LOADED), wait: Promise.resolve({ ended: NOT_LOADED, way: null }), payload: Promise.resolve({ end: "lost", why: "link" }),
};

const RUN_MS = 60_000;
/** A program that ends waits so long for the answer to what it said last. */
const ENDS_MS = 2000;
const TIMER_MS_MAX = 2 ** 31 - 1;

export class Agent {
	readonly place: Place;
	/** The loading that counts. */
	private loaded: { readonly pi: Pi; isReady: boolean; tools?: readonly Tool[]; registry?: Registry } | null = null;
	private integration: Integration | null = null;
	private conversationId?: ConversationFact["conversation"];
	/** The core supplies this only once, not on every reload of Pi. */
	context = "";
	/** As the hello of the present link said it. */
	private said = "";
	private state: LinkState = { no: 0, is: "connecting" };
	private welcome: Welcome | null = null;
	private wake = () => {};
	private readonly link: Link;
	private readonly requests: Requests;
	private readonly channels = new Channels((frame) => this.link.send(writeFrame(frame)));
	private readonly payloads = new WeakMap<object, Promise<Payload>>();
	/** Nobody waits for these any more, and the core hasn't been told. */
	private readonly given = new Set<RequestId>();
	private readonly waits = new Set<() => void>();
	/** Tools that were on, and that the core didn't offer. */
	private readonly switchedOff = new Set<string>();
	private readonly news = new News((seq) => this.tells({ type: "news.seen", seq }));
	private readonly events = new Events((message) => (this.tells(message) && message.type === "events.subscribe" ? this.pings() : null));
	/** Once this pong is here the core has all that it was told on this link, and the next one can come. */
	private readBy: number | null = null;
	private readonly calls = new Calls((link, call, answer) => {
		if (link === this.state.no) this.tells({ type: "answer", call, answer });
		this.saysAnew();
	});
	private readonly reports = new Reports({
		link: () => (this.isLive ? this.state.no : null),
		now: () => (this.loaded?.isReady ? this.loaded.pi.now() : null),
		send: (report) => this.requests.send({ ...report, type: "agent.report" } as Command, true) as Promise<Ended<"agent.report">>,
		accepted: (reply, starts) => { if (starts) this.context = reply.context ?? ""; },
		moved: (refusal) => (refusal && this.loaded?.pi.refused?.(refusal), this.stirs()),
	});

	constructor(place: Place) {
		this.place = place;
		const world = unixSocket(place, (token) => ({ kind: "integration", token, integration: this.integration! }), (wake) => (this.wake = wake));
		this.requests = new Requests({
			newRun: () => world.random(),
			send: (message) => this.link.send(message),
			encode: writeRequest,
			covers: () => true, // (it has no views that an answer could wait for)
			answered: (_, reply) => this.expects(reply),
			moved: () => {},
		});
		this.link = new Link(world, {
			run: () => ((this.said = JSON.stringify(this.integration)), this.requests.inHello()),
			beginRun: () => this.requests.giveUp(),
			welcome: (welcome) => this.welcomed(welcome),
			message: (message) => this.message(message),
			frame: (frame) => this.channels.frame(frame),
			lost: () => (this.channels.lost(), this.requests.lost(), this.calls.lost()),
			forget: () => this.requests.giveUp(),
			otherBuild: (refusal) => this.link.stop(refusal),
			state: (state) => this.moves(state),
			mark: () => this.requests.mark(),
			isWaiting: () => this.requests.isWaiting,
		});
	}

	/** The extension is loaded, or loaded anew. The one before does nothing any more. */
	loads(pi: Pi): Loaded {
		this.retires();
		this.events.listen(null);
		this.news.begins();
		const loaded = (this.loaded = { pi, isReady: false });
		this.stirs();
		const each = ([name, instead]: [string, unknown]) => [name, (...args: never[]) => (this.loaded === loaded ? (this[name as keyof Loaded] as (...args: never[]) => unknown)(...args) : instead)];
		return Object.fromEntries(Object.entries(INSTEAD).map(each)) as Loaded;
	}
	/** What was loaded does nothing any more, and nothing else is. What it saw still arrives. */
	retires(): void {
		this.loaded?.pi.retired?.();
		this.loaded = null;
		this.calls.retires();
		this.stirs();
	}
	/** The program is about to end. It waits until the core has answered all that was reported, but not longer than this. Whether
	 *  it did. (A result counts once its report was answered.) */
	async ends(ms = ENDS_MS): Promise<boolean> {
		if (this.state.is === "away") this.wake();
		await this.until(() => this.reports.isTold || this.reports.isHopeless || this.isOver, ms);
		const { isTold } = this.reports;
		this.retires();
		this.link.dispose();
		this.moves({ no: this.state.no, is: "stopped" });
		this.requests.giveUp();
		this.reports.drops();
		for (const [name, agent] of agents()) if (agent === this) agents().delete(name);
		return isTold;
	}

	// ---- the link

	private isLive = false;
	/** No link comes any more by itself. */
	private isOver = false;
	private tells(message: ClientMessage): boolean { return this.link.send(writeMessage(message)); }
	/** The number of a ping: its pong says that the core has read all before it. `null`: there is no link. */
	private pings(): number | null {
		const n = this.requests.mark();
		return this.tells({ type: "ping", n }) ? n : null;
	}
	private moves(state: LinkState): void {
		[this.state, this.isLive, this.isOver] = [state, state.is === "live", state.is === "unpaired" || state.is === "stopped"];
		this.loaded?.pi.changed?.(state, this.welcome);
		this.stirs();
	}
	/** Something is another way now: whoever waits for that looks again. */
	private stirs(): void { for (const look of [...this.waits]) look(); }
	/** Whether it came to that in time. While somebody waits here, the program doesn't end by itself. */
	private until(is: () => boolean, ms: number, signal?: AbortSignal): Promise<boolean> {
		return new Promise((done) => {
			const over = (came: boolean) => (clearTimeout(timer), signal?.removeEventListener("abort", stop), this.waits.delete(look), done(came));
			const look = () => is() && over(true), stop = () => over(false);
			const timer = setTimeout(stop, Math.min(ms, TIMER_MS_MAX));
			signal?.addEventListener("abort", stop);
			this.waits.add(look);
			signal?.aborted ? stop() : look();
		});
	}
	private welcomed(welcome: Welcome): void {
		this.welcome = welcome;
		this.requests.welcome(welcome);
		this.link.live();
		this.tellsGiven();
		for (const it of [this.news, this.events]) it.linked();
		this.switches();
		this.reports.goes();
	}
	private message(message: CoreMessage): void {
		switch (message.type) {
			case "result":
			case "finished":
				return this.requests.heard(message) ? undefined : this.link.broken("An answer of Deckhand's is missing, or is to nothing that was asked.");
			case "pong":
				if (!this.requests.proves(message.n)) return this.link.broken("Deckhand lost something that was asked.");
				this.events.pong(message.n);
				return message.n === this.readBy && this.isOther ? this.link.start() : undefined;
			case "call":
				return this.calls.came({ link: this.state.no, ...message });
			case "news":
				return queueMicrotask(() => (this.takes(message.news), this.offers())); // (after what the answers before it bring about)
			case "event":
				return this.events.came(message);
			case "missed":
				return this.events.missed(message.to);
		}
	}
	/** What a new answer announces comes right behind it. */
	private expects(reply: unknown): void {
		for (const of of Object.values((reply ?? {}) as { [field: string]: Streamed | null })) {
			if (typeof of?.channel !== "number" || typeof of.bytes !== "number" || typeof of.hash !== "string") continue;
			this.payloads.set(of, new Promise((done) => this.channels.receive(of, DOC_BYTES_MAX, done)));
		}
	}
	/** The bytes that a reply speaks of, like the text of `doc.open`. */
	payload(of: Streamed): Promise<Payload> { return this.payloads.get(of) ?? Promise.resolve({ end: "lost", why: "link" }); }

	// ---- what is loaded

	/** The initial hello promises no tools. Pi registers at session_start, once it knows the offer;
	 *  resources_discover publishes the winners. A reload can reuse the same link and offer. */
	async offer(version: string, ms = 1000): Promise<Welcome | null> {
		const { loaded } = this;
		if (!this.integration) this.registered(version, [], { active: () => [], activate: () => {}, isOurs: () => false });
		await this.until(() => this.isLive || this.isOver || this.loaded !== loaded, ms);
		return this.loaded === loaded && this.isLive ? this.welcome : null;
	}
	current(): boolean { return this.loaded !== null; }
	async replaced(pi: Pi, ms = 10_000): Promise<boolean> {
		return this.until(() => this.loaded?.pi !== pi && this.loaded?.isReady === true, ms);
	}

	/** Every tool was registered that will be, by whomever. The hello says which of Deckhand's are really there. Say it again when
	 *  that has changed. */
	registered(version: string, tools: readonly Tool[], registry: Registry): void {
		const { pi } = Object.assign(this.loaded!, { tools, registry }), isFirst = !this.integration;
		const names = tools.map(({ name }) => name), isOurs = (name: string) => registry.isOurs(name);
		const can: { [A in IntegrationAbility]: unknown } = { prompt: pi.prompt, notices: pi.notice, steer: pi.notice && pi.steers, reload: pi.reload, rename: pi.set_title, panels: pi.panel, images: pi.takesImages, interrupt: pi.interrupt };
		const abilities = (Object.keys(can) as IntegrationAbility[]).filter((ability) => can[ability]);
		this.integration = { harness: "pi", version, tools: names.filter(isOurs), failed: names.filter((name) => !isOurs(name)), abilities };
		isFirst ? this.link.start() : this.saysAnew();
		this.switches();
	}
	/** The core knows this extension by its hello. After a reload that can be another one, and then it needs a new link. Not while
	 *  the core waits for an answer on this one, or hasn't read it yet: with the new link it lets go of the old one. */
	private saysAnew(): void {
		if (this.isOther && (this.readBy = this.pings()) === null) this.link.start();
	}
	private get isOther(): boolean { return this.said !== "" && this.said !== JSON.stringify(this.integration) && this.calls.isEmpty && !this.isOver; }
	/** Pi can take prompts, and `now` can be asked. */
	ready(of: ConversationFact): void {
		if (this.loaded!.isReady) return;
		this.loaded!.isReady = true;
		const { resumed: _, ...same } = of;
		this.conversation(this.conversationId === of.conversation ? same : of);
		this.stirs();
		this.calls.begins(this.loaded!.pi);
		this.offers();
	}
	/** Another conversation runs, or something of this one is another way. Say it before what is seen in it. */
	conversation(of: ConversationFact): void {
		if (this.reports.begins(of)) {
			this.news.anew();
			this.context = "";
			this.conversationId = of.conversation;
		}
	}
	/** Has those of Deckhand's tools on that the core offers. That happens with each welcome. Say it when another extension has
	 *  changed what is on. */
	switches(): void {
		const { tools, registry } = this.loaded ?? {};
		if (!this.welcome || !tools || !registry) return;
		const { commands } = this.welcome, before = registry.active(), ours = tools.filter(({ name }) => registry.isOurs(name));
		const off = new Set(ours.filter((it) => it.commands && !it.commands.some((command) => commands.includes(command))).map(({ name }) => name));
		// (what somebody else has switched off stays off)
		const on = ours.map(({ name }) => name).filter((name) => !off.has(name) && this.switchedOff.delete(name) && !before.includes(name));
		const goes = before.filter((name) => off.has(name));
		for (const name of goes) this.switchedOff.add(name);
		if (on.length || goes.length) registry.activate([...before.filter((name) => !off.has(name)), ...on]);
	}

	// ---- reports and news

	/** Something was seen. It arrives, also if the link is gone just now. `takesNews`: a turn begins, and what comes back in `news`
	 *  goes into it, with all else that waits. Only then this waits for the answer, and not longer than `ms`. */
	async report(facts: readonly Fact[], { takesNews = false, waitForReply = takesNews, ms = ENDS_MS }: { takesNews?: boolean; waitForReply?: boolean; ms?: number } = {}): Promise<{ reply: Reply | null; news: Way | null }> {
		const { loaded } = this;
		let isLate = !takesNews, reply: Reply | null | undefined;
		this.reports.say(facts, takesNews, (it) => {
			reply = it;
			// An empty report reply must not take deferred news away from a queued turn.
			if (it?.news?.length) {
				this.takes(it.news);
				if (isLate) this.offers();
			}
			this.stirs();
		});
		if (!waitForReply) return { reply: null, news: null };
		isLate = !(await this.until(() => reply !== undefined, ms));
		return { reply: reply ?? null, news: takesNews ? this.hands(this.news.loose(true), loaded) : null };
	}
	/** Whoever asked puts it before the model, unless another loading has taken their place meanwhile. */
	private hands(news: readonly Piece[], loaded: object | null): Way | null {
		if (this.loaded !== loaded) return this.offers(), null;
		return news.length ? this.news.goes(news) : null;
	}
	private takes(news: readonly Piece[]): Piece[] { return this.reports.isBeginning ? [] : this.news.came(news); }
	/** Brings the model what nobody takes there now. `again`: also if all of it was tried before. */
	offers(again = false): void {
		const pi = this.loaded?.isReady ? this.loaded.pi : null, news = pi?.notice ? this.news.loose(again) : [];
		if (!news.length) return;
		const it = this.news.goes(news);
		try {
			pi!.notice!(it);
		} catch {
			this.fails(it.way);
		}
	}

	delivery(way: number, marker?: Delivery) { return this.news.delivery(way, marker); }
	/** A message with this news goes to the model now. Which pieces belong in it: they count as shown from here on, and the others
	 *  were shown already. Ask each time. `null`: it is of an earlier program, and stays as it is. */
	shows(way: number): readonly Count[] | null {
		const got = this.news.shows(way);
		this.offers(); // (what came meanwhile)
		return got;
	}
	/** That message never gets to the model. Unless retrying a stalled notice, its news begins no turn by itself any more.
	 *  It goes along with the next that does, with `report` or `wait`, or once this says `offers(true)`. */
	fails(way: number, retry = false): void { this.news.fails(way, retry); }
	/** Hears of these events from now on, in place of those before. `null`: of none. */
	listen(asks: Asks | null, hears?: Hears): void { this.events.listen(asks, hears); }

	// ---- commands

	/** Runs a command as this agent. It never fails, and says how the command ended or what is known of it. It is sent once. Only if it
	 *  is certain that it never ran, since its link went, it is sent anew, and only while its caller waits and is still loaded. */
	async run<C extends CommandName>(type: C, args: Commands[C]["arguments"], { ms = RUN_MS, signal }: RunOptions = {}): Promise<Ended<C>> {
		const until = performance.now() + ms, left = () => until - performance.now(), { loaded } = this, isOld = () => this.loaded !== loaded;
		for (;;) {
			if (this.state.is === "away") this.wake();
			const isThere = await this.until(() => this.isLive || this.isOver || isOld(), left(), signal);
			if (isOld()) return NOT_LOADED;
			if (!isThere || this.isOver) return { end: "not_run", why: "offline" };
			let ended: Ended | undefined, isLate = false;
			const { no } = this.state, before = this.requests.size;
			void this.requests.send({ ...args, type } as unknown as Command, true).then((it) => {
				ended = it;
				if (isLate && type === "wait" && it.end === "ok") [this.takes((it.reply as Commands["wait"]["reply"]).news), this.offers()];
				this.stirs();
			});
			const id = this.requests.size > before ? [...this.requests.open(new Map(), undefined).keys()].at(-1) : undefined;
			isLate = !(await this.until(() => ended !== undefined, left(), signal));
			if (isLate && id) this.given.add(id), this.tellsGiven();
			if (isLate) return { end: "unknown" };
			const isAgain = ended!.end === "not_run" && (ended!.why === "link_lost" || ended!.why === "offline");
			// (a socket can be gone before its link knows it)
			if (!isAgain || !(await this.until(() => this.state.no !== no || this.isOver || isOld(), left(), signal))) return ended as Ended<C>;
		}
	}
	/** (While its link is gone nobody can be told. One that the core never had can't be cancelled, and that is no harm.) */
	private tellsGiven(): void {
		if (!this.isLive) return;
		const open = this.requests.open(new Map(), undefined), all = [...this.given];
		this.given.clear();
		for (const request of all) if (open.has(request)) void this.requests.send({ type: "request.cancel", request }, true);
	}
	/** As `run("wait")`, but it is never shown what it was shown before. `way`: for `shows`, if there is news in the answer. */
	async wait(args: Omit<Commands["wait"]["arguments"], "seen"> = {}, options: RunOptions = {}): Promise<{ readonly ended: Ended<"wait">; readonly way: number | null }> {
		const until = args.timeout_ms === undefined ? Infinity : performance.now() + args.timeout_ms, { loaded } = this;
		for (;;) {
			const { no } = this.state, left = Math.max(Math.ceil(until - performance.now()), 1);
			// (the core says itself when its time is up, if it has it)
			const ms = left + (this.isLive ? ENDS_MS : 0);
			const ended = await this.run("wait", { ...args, ...(until < Infinity && { timeout_ms: left }), seen: this.news.upto }, { ms, ...options });
			const isOver = options.signal?.aborted || performance.now() >= until || this.isOver || this.loaded !== loaded;
			// (it changes nothing, so if a link went and nobody can tell what became of it, or what it gave, it is asked again)
			if ((ended.end === "unknown" || ended.end === "done") && !isOver && this.state.no !== no) continue;
			if (ended.end !== "ok") return { ended, way: null };
			const news = this.takes(ended.reply.news);
			// (what it was shown by another way meanwhile ends no `wait`)
			if (ended.reply.news.length && !news.length && !isOver) continue;
			return { ended: { end: "ok", reply: { ...ended.reply, news } }, way: this.hands(news, loaded)?.way ?? null };
		}
	}
}

/** For all copies of this file in the program: Pi loads the extension anew with each reload. */
const agents = (): Map<string, Agent> => ((globalThis as { [key: symbol]: unknown })[Symbol.for("deckhand.core.agents")] ??= new Map()) as Map<string, Agent>;

/** The agent of this name in this program. It is made once, by whoever has its place, and found without it later. With another place
 *  it is another one, and the one before ends. `pid`: of the program that the token was made for, as its starter says. `null`: there is
 *  none, or the token is another program's. */
export function agentOf(name: string, place?: Place & { readonly pid: number }): Agent | null {
	const there = agents().get(name) ?? null;
	if (!place) return there;
	if (place.pid !== process.pid) return null;
	if (there?.place.token === place.token && there.place.socket === place.socket) return there;
	there?.retires();
	void there?.ends();
	const agent = new Agent(place);
	agents().set(name, agent);
	return agent;
}
