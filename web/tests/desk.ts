// The new page on a screen, over the core's real engine: a desk with something of everything on it, and a hand that presses, types
// and reads. What the core shows of who is where moves as it does in the core: each command that goes somewhere moves `desk`.
// Not a test file itself.

import assert from "node:assert/strict";
import type { AgentRow, AgentTab, AskRow, AttentionRow, Command, CommandName, Commands, ProjectId, SessionId, SessionRow, TabId, TabRow, TabShows, Views } from "../src/net/protocol.ts";
import { Core } from "../src/net/core.ts";
import type { Browser } from "./browser.ts";
import type { Documents } from "../src/page/doc/documents.ts";
import type { Page } from "../src/page/store/page.ts";
import type { StandInCore } from "./core.ts";
import { FakeEvent, flush, loadBundle, withDom, type Bundle, type FakeElement } from "./fakedom.ts";
import { TerminalsCore } from "./terminals.ts";
import { XTERM } from "./xterm.ts";

export const LINUX = "1".repeat(16);
/** Of the first tab in session n. */
const tabId = (n: number) => `tab_${n * 10}` as TabId;
export const session = (n: number, more: Partial<SessionRow> = {}): SessionRow => ({ session: `ses_${n}`, title: `Session ${n}`, mark: "quiet", unseen: false, placement: "host", missing: false, hidden: false, tabs: [tabId(n)], main: tabId(n), active: tabId(n), created: n, unsent_comments: 0, project: "prj_1", ...more });
export const tab = (id: TabId, of: SessionId, shows: TabShows, more: Partial<TabRow> = {}): TabRow => ({ tab: id, session: of, title: `Title ${id}`, mark: "quiet", unseen: false, placement: "host", preview: false, pinned: false, shows, ...more });
export const agentIn = (n: number, more: Partial<AgentTab> = {}): TabShows => ({ kind: "agent", agent: `agt_${n}`, ...more });
const agent = (n: number, more: Partial<AgentRow> = {}): AgentRow => ({ agent: `agt_${n}`, harness: "pi", role: "tab_agent", activity: { state: "idle" }, placement: "host", confinement: "none", tab: tabId(n), session: `ses_${n}`, model: "m", ...more });
const project = (n: number, name: string, more: object = {}) => ({ project: `prj_${n}` as const, name, folder: `@${"0".repeat(32)}/w`, repository: true, mark: "quiet" as const, unseen: false, missing: false, temporary: false, hidden: false, ...more });
export const keyed = <R extends object, K extends keyof R>(by: K, rows: readonly R[]) => Object.fromEntries(rows.map((row) => [row[by], row]));
export const asked = (ask: `ask_${number}`, what: AskRow["asked"], more: Partial<AskRow> = {}): AskRow => ({ ask, by: { kind: "agent", agent: "agt_3", role: "tab_agent" }, at: 1, asked: what, ...more });
export const needs = (n: number, more: Partial<AttentionRow> = {}): AttentionRow => ({ mark: "question", unseen: false, title: `Session ${n}`, at: n, session: `ses_${n}`, tab: tabId(n), ...more });
export const at = (session?: SessionId, tab?: TabId): Views => ({ desk: { atlas_open: false, left_tab: "sessions", ...(session && { session }), ...(tab && { tab }) } });
export const SAY_MORE = { asked: { item: "more", question: "Say more" }, free_text: true, rev: 1, state: { state: "open" } } as const;

/** One is at work with a tab of each kind, two waits at a permission, three has questions, four is done, five is Atlas. */
export function desk(): Views {
  const machine = { os: "macos", arch: "arm64" };
  return {
    ...at("ses_1", "tab_10"),
    projects: keyed("project", [project(1, "app", { branch: "main" }), project(2, "secret", { hidden: true }), { ...project(3, "far"), project: `prj_3@${LINUX}` }]),
    workspaces: { here: { ...machine, machine: "0".repeat(16), name: "Studio", state: "here" }, machines: [{ ...machine, machine: LINUX, name: "Linux box", state: "offline" }], order: ["prj_1", `prj_3@${LINUX}`], recent: [], docks: [], recipes: [] },
    sessions: keyed("session", [
      session(1, { mark: "working", tabs: ["tab_10", "tab_11", "tab_12", "tab_13", "tab_14", "tab_15"] }),
      session(2, { mark: "waiting" }), session(3, { mark: "question" }), session(4, { project: undefined }), session(5, { title: "Atlas", tabs: ["tab_50"] }), session(6, { title: "Put away", hidden: true }),
    ]),
    tabs: keyed("tab", [
      tab("tab_10", "ses_1", agentIn(1, { panels: [{ panel: "tasks", title: "Tasks", rows: [{ id: "r1", text: "Build", actions: [{ id: "stop", label: "Stop it" }] }] }] }), { mark: "working" }),
      tab("tab_11", "ses_1", { kind: "shell", state: "exited" }), tab("tab_12", "ses_1", { kind: "doc", view: "editor", path: "a.txt", doc: "doc_1" }), tab("tab_13", "ses_1", { kind: "changes", root: `@${"0".repeat(32)}/w` }),
      tab("tab_14", "ses_1", { kind: "browser", url: "https://a.b", loading: false, page: "open", private_page: false, per_cent_zoom: 100 }), tab("tab_15", "ses_1", { kind: "shell", state: "running" }),
      tab("tab_20", "ses_2", agentIn(2), { mark: "waiting" }), tab("tab_30", "ses_3", agentIn(3, { action_items: [SAY_MORE] }), { mark: "question" }), tab("tab_40", "ses_4", agentIn(4)), tab("tab_50", "ses_5", { kind: "atlas", page: "inbox" }, { pinned: true }),
    ]),
    agents: keyed("agent", [agent(1), agent(2, { harness: "claude" }), agent(3), agent(4, { last_message: "All is done." })]),
    atlas: { name: "Atlas", open: false, mark: "quiet", unread: 0, proposals: [], memory_indexing: false, session: "ses_5" },
    docs: { doc_1: { doc: "doc_1", path: "a.txt", rev: 3, saved: 1, disk: "same", line_end: "lf", readonly: false, tabs: ["tab_12"], recovery: "kept" } },
    history: keyed("conversation", [{ conversation: "conv_old", harness: "pi", title: "An earlier one", changed: 5, hidden: false, gone: false, project: "prj_1" }, { conversation: "conv_gone", harness: "pi", title: "Lost", changed: 6, hidden: false, gone: true, project: "prj_1" }]),
    confirmations: keyed("ask", [
      asked("ask_1002", { kind: "terminal", question: "Run rm -rf build?" }, { session: "ses_2", tab: "tab_20" }),
      asked("ask_1003", { kind: "question", question: "Which one?", options: [{ label: "Red" }, { label: "Blue", about: "calm" }], several: false, free_text: false }, { session: "ses_3", tab: "tab_30" }),
    ]),
    attention: { rows: [needs(2, { mark: "waiting", ask: "ask_1002" }), needs(3, { ask: "ask_1003" }), needs(4, { mark: "unseen" })], proposals: 0, mail: 0 },
  } as Views;
}

/** The first one's agent has. */
export const crashed = (): Views => ({ agents: { ...desk().agents, agt_1: agent(1, { activity: { state: "exited", outcome: { result: "failed", code: "program_failed", message: "It crashed." } } }) } });
/** The engine counts a mark into `notifications` with each command, so what a bell shows is put there after it. */
export const bell = (...rows: NonNullable<Views["notifications"]>["rows"]): Views => ({ notifications: { unread: rows.filter((it) => !it.read).length, rows } });

const PAGE = `export { App } from "../page/app/App.tsx";\nexport { usePage } from "../page/app/context.ts";\nexport { Documents } from "../page/doc/documents.ts";`;
/** `hasTerminals`: the page's own, over xterm.js without a layout. */
const pageBundle = (hasTerminals: boolean) => (hasTerminals ? loadBundle(`${PAGE}\nexport { Terminal } from "../page/terminal/Terminal.tsx";\nexport { gridOf } from "../page/terminal/ofpage.ts";`, undefined, [XTERM]) : loadBundle(PAGE));
const TERMINAL = "terminal of ";
const parts = (b: Bundle, reaches: (page: Page) => void) => ({
  Terminal: ({ tab, isShown }: { tab: TabId; isShown: boolean }) => (reaches(b.usePage()), b.h("div", { class: "a-terminal", "data-shown": String(isShown) }, TERMINAL + tab)),
  Document: ({ tab }: { tab: TabId }) => b.h("div", null, `document of ${tab}`),
  gridOf: () => ({ cols: 80, rows: 24, width: 640, height: 384 }),
  ...(b.Terminal && { Terminal: (props: object) => (reaches(b.usePage()), b.h(b.Terminal, props)), gridOf: b.gridOf }),
});

/** Everything that a hand and an eye do on the page. */
export class Hand {
  readonly root: FakeElement;
  readonly core: StandInCore;
  constructor(root: FakeElement, core: StandInCore) {
    [this.root, this.core] = [root, core];
  }
  async pass(ms = 20): Promise<void> {
    for (const _ of [1, 2]) await flush();
    await this.core.clock.pass(ms);
    for (const _ of [1, 2, 3]) await flush();
  }
  get text(): string {
    return this.root.textContent;
  }
  nameOf(it: FakeElement): string {
    return it.getAttribute("aria-label") ?? it.textContent.trim();
  }
  buttons(name: string | RegExp = /./): FakeElement[] {
    return this.root.findAll((it) => it.localName === "button" && (typeof name === "string" ? this.nameOf(it) === name : name.test(this.nameOf(it))));
  }
  button(name: string | RegExp): FakeElement {
    const [it] = this.buttons(name);
    assert.ok(it, `no button ${name} in ${JSON.stringify(this.buttons().map((it) => this.nameOf(it)))}`);
    return it;
  }
  async press(name: string | RegExp): Promise<void> {
    this.button(name).click();
    await this.pass();
  }
  field(name: string): FakeElement {
    const it = this.root.find((it) => ["input", "textarea"].includes(it.localName) && it.getAttribute("aria-label") === name);
    assert.ok(it, `no field ${name}`);
    return it;
  }
  async types(name: string, text: string): Promise<void> {
    this.field(name).typeIn(text);
    await this.pass();
  }
  /** Enter in this field. */
  async sends(name: string): Promise<void> {
    this.field(name).closest("form")!.dispatchEvent(new FakeEvent("submit", { bubbles: true }));
    await this.pass();
  }
  dialog(name: string): FakeElement | null {
    return this.root.find((it) => /dialog$/.test(it.getAttribute("role") ?? "") && it.getAttribute("aria-label") === name);
  }
  /** Commands that were done or refused, in order. Without those that only go somewhere. */
  sent(): Command[] {
    return this.core.heard.flatMap((it) => (it.type === "command" && !GOES.includes(it.command.type) ? [it.command] : []));
  }
  last(): Command | undefined {
    return this.core.heard.flatMap((it) => (it.type === "command" ? [it.command] : [])).at(-1);
  }
}
const GOES: readonly CommandName[] = ["session.focus", "session.show_none", "tab.focus", "request.outcome"];

export interface Opens {
  readonly views?: Views;
  readonly isPhone?: boolean;
  /** Where the browser opened it. */
  readonly hash?: string;
  /** With the page's own terminals. */
  readonly hasTerminals?: boolean;
  /** The first pointer is a finger. Else what a phone has. */
  readonly isFinger?: boolean;
}
export interface OnScreen {
  readonly core: TerminalsCore;
  readonly browser: Browser;
  readonly page: Core;
  readonly hand: Hand;
  readonly isPhone: boolean;
  /** The page's own. */
  readonly documents: Documents;
  /** What a terminal can ask of the page around it, once there was one. */
  readonly ui: () => Page;
  readonly win: { location: { hash: string }; send(type: string, event?: FakeEvent): void };
}
export async function onScreen({ views = {}, isPhone = false, hash = "", hasTerminals = false, isFinger = isPhone }: Opens, run: (it: OnScreen) => Promise<void>): Promise<void> {
  const b = await pageBundle(hasTerminals), core = new TerminalsCore({ views: { ...desk(), ...views } }), browser = core.browser(), page = new Core(browser);
  let project: ProjectId | undefined;
  const goes = <C extends "session.focus" | "tab.focus" | "session.show_none" | "project.select">(type: C, to: (args: Commands[C]["arguments"]) => Views) =>
    core.on(type, (args) => {
      const { desk } = to(args);
      core.show({ desk: { ...desk!, ...(project && { project }) } });
      return {} as Commands[C]["reply"];
    });
  goes("session.focus", ({ session }) => at(session, `tab_${session.slice(4)}0` as TabId));
  goes("tab.focus", ({ tab }) => at(`ses_${tab[4]}` as SessionId, tab));
  goes("session.show_none", () => at());
  goes("project.select", (args) => ((project = args.project), at()));
  core.on("agent.send", () => ({ mail: "mail_1", state: "delivered" }));
  core.on("agent.resume", () => ({ agent: "agt_1" }));
  core.on("agent.restart", () => ({ now: ["agt_1"], once_idle: [], cant: [] }));
  core.on("session.open", () => ({ session: "ses_4", tab: "tab_40" }));
  core.on("shell.open", () => ({ session: "ses_4", tab: "tab_40" }));
  core.on("file.trash", () => ({ trashed: [], failed: [] }));
  await withDom(b, async ({ root }) => {
    const g = globalThis as any, listeners = new Map<string, Set<(event?: FakeEvent) => void>>(), { document: doc, window: win } = g;
    doc.hasFocus = () => true;
    Object.assign(win, {
      location: { hash, pathname: "/", search: "" },
      history: { replaceState: (_: unknown, __: string, url: string) => (win.location.hash = url.split("#")[1] ?? "") },
      matchMedia: (query: string) => ({ matches: (isPhone && query.includes("max-width")) || (isFinger && query.includes("(pointer: coarse")), addEventListener() {}, removeEventListener() {} }),
      addEventListener: (type: string, does: () => void) => (listeners.get(type) ?? listeners.set(type, new Set()).get(type)!).add(does),
      removeEventListener: (type: string, does: () => void) => listeners.get(type)?.delete(does),
      send: (type: string, event?: FakeEvent) => listeners.get(type)?.forEach((does) => does(event)),
    });
    const hand = new Hand(root, core);
    let reached: Page;
    b.render(b.h(b.App, { core: page, parts: parts(b, (it) => (reached = it)) }), root as unknown as Element);
    await flush();
    page.start();
    await hand.pass();
    await run({ core, browser, page, hand, win, isPhone, documents: b.Documents.get(page), ui: () => reached });
    b.render(null, root as unknown as Element);
    await flush();
  });
  page.dispose();
  core.check();
}
