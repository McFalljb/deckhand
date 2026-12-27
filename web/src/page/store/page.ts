// The page's own state, and what the user does on it: which screen, drawer or sheet is open, what is typed, and what they are told.
// All else is the core's, and read from its views.
//
// **Which session and tab are on the screen is the core's, too** (`view.desk`): each page has its own there. So the core knows what
// the user has seen, and a page that shows Now says so (`session.show_none`). To a page that it doesn't know the core gives what the
// machine's own window shows. That is never what the user had here, so this page then says where it was: at first, on Now.
//
// **What is here belongs to one of three, and goes with it:**
//
//   to a pairing   everything. When it ends all of it goes, and what is answered later is told to nobody (`endsPairing`)
//   to a store     whatever holds an id of the core's: where the user was, is and wants to go, what they look into, and the drawer
//                  and sheet over it. In another store the same id is something else, so the page begins on Now. What was typed
//                  has lost its place and stays to be read, and messages stay (`endsStore`)
//   to a request   only that it is on its way

import { createStore, type StoreApi } from "zustand/vanilla";
import type { Confirm } from "../../net/asks.ts";
import type { Core, RunOptions, Runs } from "../../net/core.ts";
import type { AccountName, AgentId, Commands, ConversationId, FileArg, HarnessId, JobId, Line, PluginCall, ProjectId, SessionId, StartSize, TabId, Views, Welcome } from "../../net/protocol.ts";
import type { Ended } from "../../net/requests.ts";
import { Documents } from "../doc/documents.ts";
import type { Parts } from "../parts.ts";
import { words } from "../words.ts";
import { close, sameStore, type Asks, type Closes } from "./closing.ts";
import { allOver, isEmpty, newDrafts } from "./drafts.ts";
import { activePlugins, CHATS, machineIn, type Picked, type Space } from "./select.ts";

export type PageName = "now" | "spaces" | "atlas" | "jobs";
export type Drawer = "sessions" | "tabs" | "notices" | "session" | "new" | "settings" | "plugins" | "services" | "files";
/** What stands over all else and wants an answer. `link`, `copy` and `select`: of a terminal. */
export type Sheet = { readonly is: "read"; readonly agent: AgentId } | { readonly is: "closing"; readonly asks: Asks } | { readonly is: "link"; readonly url: string } | { readonly is: "copy"; readonly text: string } | { readonly is: "select"; readonly text: string };
/** What is on the screen: a session with one of its tabs, or a page. */
export type Place = { readonly session: SessionId; readonly tab: TabId | null } | null;
export interface Toast {
  readonly id: number;
  readonly text: string;
  readonly isBad: boolean;
}
export interface Ui {
  readonly isPhone: boolean;
  readonly page: PageName;
  /** What is looked into on the page of the projects. Which project is selected the core says, once it has answered (`spaceIn`). */
  readonly space: typeof CHATS | "selected" | { readonly going: ProjectId } | null;
  /** The one that is looked into on the page of the jobs. */
  readonly job: JobId | null;
  readonly drawer: Drawer | null;
  /** What is typed in the palette, while it is open. */
  readonly palette: string | null;
  readonly sheet: Sheet | null;
  readonly hasSidebar: boolean;
  readonly hasInspector: boolean;
  /** Where the user goes now. It shows at once, and until the core has answered. */
  readonly going: { readonly to: Place } | null;
  readonly toasts: readonly Toast[];
}
const BEGINS = { page: "now", space: null, job: null, drawer: null, palette: null, sheet: null, going: { to: null } } as const;
const TOAST_MS = 3500;
const BAD_TOAST_MS = 7000;

export const spaceIn = ({ space }: Pick<Ui, "space">, { desk }: Views): Space | null => (space === "selected" ? (desk?.project ?? null) : typeof space === "string" ? space : (space?.going ?? null));
export function placeOf({ going }: Pick<Ui, "going">, { desk, sessions }: Views): Place {
  if (!going) return desk?.session ? { session: desk.session, tab: desk.tab ?? null } : null;
  // (without a tab: the core takes the one that was last on the screen there)
  return going.to && { ...going.to, tab: going.to.tab ?? sessions?.[going.to.session]?.active ?? null };
}

/** Whether something stands over the page: then nothing types into what is under it. */
export const isCovered = ({ drawer, sheet, palette }: Ui): boolean => drawer !== null || sheet !== null || palette !== null;

/** What goes to a tab, or to a session. */
export const goesBy = (tab: TabId | null | undefined): "tab.focus" | "session.focus" => (tab ? "tab.focus" : "session.focus");

/** What an agent is started with. `model` and `asks` aren't sent: they are what the user read, so another one is another start. */
type Start = Picked & { readonly harness: HarnessId; readonly account?: AccountName; readonly model?: Line; readonly asks: boolean };
/** A press as the whole thing that it does: something below, with all that it is for. */
export type Act = { [M in Does]: readonly [M, ...Parameters<Page[M]>] }[Does];
type Does = "asks" | "plugin" | "toSession" | "toPage" | "looksInto" | "toNextNeeding" | "opens" | "newShell" | "resumesAgent" | "restarts" | "closes" | "starts" | "run" | "toLine";
/** Which one it is. A button has it as its `key`: if it would do another thing by now, it is another button. */
export const keyOf = (act: Act): string => JSON.stringify(act);

export class Page {
  readonly core: Core;
  readonly parts: Parts;
  readonly ui: StoreApi<Ui> = createStore<Ui>(() => ({ ...BEGINS, isPhone: false, hasSidebar: true, hasInspector: true, toasts: [] }));
  readonly drafts = newDrafts();
  private readonly timers = new Set<number>();
  private readonly offs: (() => void)[];
  private toasts = 0;
  /** How often the user has gone somewhere. */
  private moves = 0;
  /** Which one it is, of those that this page has had. */
  private pairing = 0;
  /** The core's last word to this page on who it is, of a link that was live. */
  private knownBy: Welcome | null = null;
  /** What was on the screen last, while the core knew this page. */
  private was: Place = null;
  /** Where the user wants to be as soon as the link is live. */
  private wants: { readonly to: Place } | null = null;

  constructor(core: Core, parts: Parts) {
    [this.core, this.parts] = [core, parts];
    this.offs = [
      core.hear("toast", ({ text, tone }) => this.says(text, tone === "danger" || tone === "warning")),
      core.holdsUnsent(() => [...this.drafts.getState().values()].some((it) => !isEmpty(it))),
      core.onLive(() => this.isLive()),
      core.shown.subscribe(({ welcome, views, link }, before) => {
        if ((!welcome && before.welcome) || (link.is === "unpaired" && before.link.is !== "unpaired")) this.endsPairing();
        else if (welcome && before.welcome && welcome.store_epoch !== before.welcome.store_epoch) this.endsStore();
        // (what is marked or chosen there is of the views of that link)
        if (before.link.is === "live" && link.is !== "live") this.ui.setState(({ drawer }) => ({ palette: null, drawer: drawer === "new" ? null : drawer }));
        if (welcome && welcome === this.knownBy) this.was = placeOf(this.ui.getState(), views);
      }),
    ];
  }
  dispose(): void {
    this.offs.forEach((off) => off());
    this.timers.forEach((timer) => clearTimeout(timer));
  }
  private endsPairing(): void {
    this.endsStore();
    this.pairing++;
    this.drafts.setState(new Map(), true);
    this.timers.forEach((timer) => clearTimeout(timer));
    this.timers.clear();
    this.ui.setState({ toasts: [] });
  }
  private endsStore(): void {
    this.was = this.wants = null;
    this.ui.setState(BEGINS);
    allOver(this.drafts);
  }
  private isLive(): void {
    const { welcome } = this.core.shown.getState();
    // (without `again` the core doesn't know this page, or has nothing to tell it. It does no harm to say it twice)
    if (welcome !== this.knownBy && !welcome!.again) this.wants ??= { to: this.was };
    this.knownBy = welcome;
    const { wants } = this;
    this.wants = null;
    if (wants) void this.goes(wants.to);
  }

  // ---- where the user is

  /** Goes there now, or once the link is live. */
  async goes(to: Place): Promise<void> {
    this.moves++;
    const { is } = this.core.shown.getState().link;
    if (is === "unpaired") return;
    if (is !== "live") {
      this.wants = { to };
      return;
    }
    const going = { to };
    this.ui.setState({ going, drawer: null, sheet: null, palette: null });
    // (a browser that may not say that it shows none still shows the page)
    if (!to && !this.core.can("session.show_none")) return;
    await (!to ? this.run("session.show_none", {}) : to.tab ? this.run("tab.focus", { tab: to.tab }) : this.run("session.focus", { session: to.session }));
    // (by now the user can have gone on)
    if (this.ui.getState().going === going) this.ui.setState({ going: null });
  }
  /** `tab`: `null` for the one that was last on the screen there. */
  toSession(session: SessionId, tab: TabId | null = null): void {
    void this.goes({ session, tab });
  }
  toPage(page: PageName, space: Ui["space"] = null, job: JobId | null = null): void {
    this.ui.setState({ page, space, job });
    void this.goes(null);
  }
  async looksInto(project: ProjectId): Promise<void> {
    const space = { going: project };
    this.toPage("spaces", space);
    const { end } = await this.run("project.select", { project });
    if (this.ui.getState().space === space) this.ui.setState({ space: end === "refused" || end === "not_run" ? null : "selected" });
  }
  opens(drawer: Drawer | null): void {
    this.ui.setState({ drawer });
  }
  /** Opens the palette with this in it. `null` closes it. */
  seeks(palette: string | null): void {
    this.ui.setState({ palette });
  }
  asks(sheet: Sheet | null): void {
    this.ui.setState({ sheet });
  }

  // ---- what the user does

  readonly does = ([name, ...args]: Act): void => void (this[name] as (...args: unknown[]) => unknown).apply(this, args);
  /** The package shown owns this gesture, even when a palette closes before doing it. */
  async plugin(call: PluginCall | Pick<PluginCall, "plugin" | "package">): Promise<void> {
    const { views } = this.core.shown.getState();
    if ("action" in call) {
      const it = activePlugins(views).find(({ about }) => about.plugin === call.plugin && about.package === call.package);
      if (!it) return;
      const current = placeOf(this.ui.getState(), views)?.session;
      const expected = current && machineIn(call.plugin) === machineIn(current) ? current : undefined;
      if (expected !== call.session) return;
      const barMatches = it.shown.bars.some((bar) =>
        bar.action === call.action
        && ("all" in bar.on ? machineIn(call.plugin) === (current ? machineIn(current) : null) : bar.on.session === current),
      );
      if (!it.shown.actions.some((a) => a.id === call.action) && !barMatches) return;
      await this.run("plugin.action", call);
    } else {
      if (machineIn(call.plugin) !== null) return;
      if (views.plugins && views.plugins[call.plugin]?.about.package !== call.package) return;
      const ended = await this.run("plugin.disable", { which: { plugin: call.plugin } });
      if (ended.end === "ok" && ended.reply.warnings.length) this.says(ended.reply.warnings.join(" "), true);
    }
  }
  toLine(tab: TabId, line: number, _name: string): void {
    if (!Documents.get(this.core).does(tab, { line })) this.says("This file isn't open in an editor here.", true);
  }
  /** Runs a command, and says how it ended unless it is just done. Whoever calls this shows until then that it goes on. */
  run<C extends Runs>(type: C, args: Commands[C]["arguments"], options?: RunOptions): Promise<Ended<C>> {
    return this.told(this.core.run(type, args, options));
  }
  /** The user's yes or no to what they read. */
  async decides(it: Confirm, yes: boolean): Promise<void> {
    await this.told(this.core.decide(it, yes));
  }
  private async told<E extends Ended>(work: Promise<E>): Promise<E> {
    const { pairing } = this, ended = await work;
    if (pairing === this.pairing) this.tells(ended);
    return ended;
  }
  private tells(ended: Ended): void {
    const said = words(ended);
    // (a no is what the user wanted)
    if (said) this.says(said, !(ended.end === "refused" && ended.refusal.code === "declined"));
  }
  /** Goes on with a conversation that isn't open. */
  resumes(conversation: ConversationId): Promise<unknown> {
    return this.shows(this.run("session.open", { conversation, size: this.size() }));
  }
  /** A session of its own. */
  async starts({ harness, account, space, revision }: Start): Promise<void> {
    const place = { kind: "session", ...(space !== CHATS && { project: space }) } as const;
    const ended = await this.shows(this.run("agent.start", { harness, place, ...(account && { account }), ...(revision && { launch_revision: revision }), size: this.size() }));
    if (ended.end === "ok" && ended.reply.warnings?.length) this.says(ended.reply.warnings.join(" "), true);
  }
  startsAtlas(): Promise<unknown> {
    return this.shows(this.run("atlas.start", {}));
  }
  async toNextNeeding(): Promise<void> {
    const ended = await this.shows(this.run("session.next_needing_you", {}));
    if (ended.end === "ok" && !ended.reply.session) this.says("Nothing needs you.");
  }
  newShell(session: SessionId): Promise<unknown> {
    return this.shows(this.run("shell.open", { session, size: this.size() }));
  }
  /** One that has ended goes on with its conversation. */
  async resumesAgent(agent: `agt_${string}`): Promise<void> {
    await this.run("agent.resume", { what: { kind: "agent", agent }, size: this.size() });
  }
  async restarts(agent: `agt_${string}`): Promise<void> {
    const ended = await this.run("agent.restart", { which: { kind: "one", agent } });
    if (ended.end === "ok" && ended.reply.cant.length) this.says("Deckhand couldn't restart this agent.", true);
  }
  startsWorktree(project: ProjectId, path: FileArg): Promise<Ended<"worktree.session">> {
    return this.shows(this.run("worktree.session", { project, path, size: this.size() }));
  }
  /** True while the user is still in the same pairing, store, and place (no navigation, palette, or different drawer). */
  stillHere(): () => boolean {
    const { pairing, moves } = this, isSame = sameStore(this.core), { drawer: from } = this.ui.getState();
    return () => {
      const { drawer, palette } = this.ui.getState();
      return pairing === this.pairing && isSame() && moves === this.moves && palette === null && (!drawer || drawer === from);
    };
  }
  /** What was opened comes to the front, if the core hasn't put it there and the user hasn't chosen anything else since. */
  private async shows<C extends "session.open" | "shell.open" | "agent.start" | "atlas.start" | "session.next_needing_you" | "worktree.session">(opens: Promise<Ended<C>>): Promise<Ended<C>> {
    const still = this.stillHere(), opened = await opens;
    if (opened.end !== "ok" || !still()) return opened;
    const { session, tab = null } = opened.reply as { readonly session?: SessionId; readonly tab?: TabId };
    if (!session) return opened;
    this.ui.setState({ drawer: null });
    const { desk } = this.core.shown.getState().views;
    if ((desk?.session !== session || (tab && desk.tab !== tab)) && this.core.can(goesBy(tab))) this.toSession(session, tab);
    return opened;
  }
  /** The size that a terminal begins with which takes the place of what is on the screen. */
  size(): StartSize {
    const grid = this.parts.gridOf(placeOf(this.ui.getState(), this.core.shown.getState().views)?.tab ?? null);
    return grid ? { pane: grid } : "not_laid_out";
  }
  async closes(it: Closes, decided?: Parameters<typeof close>[2]): Promise<void> {
    this.asks(null);
    const { pairing } = this, isSame = sameStore(this.core), closed = await close(this.core, it, decided);
    if (pairing !== this.pairing || !isSame()) return;
    if (closed.is === "asks") this.asks({ is: "closing", asks: closed.asks });
    else if (closed.is === "ended") this.tells(closed.ended);
    else this.says("Not all that you typed there is in Deckhand yet, so it stays open.", true);
  }
  says(text: string, isBad = false): void {
    const toast = { id: ++this.toasts, text, isBad };
    this.ui.setState(({ toasts }) => ({ toasts: [...toasts, toast] }));
    const timer = window.setTimeout(() => {
      this.timers.delete(timer);
      this.ui.setState(({ toasts }) => ({ toasts: toasts.filter((it) => it !== toast) }));
    }, isBad ? BAD_TOAST_MS : TOAST_MS);
    this.timers.add(timer);
  }
}
