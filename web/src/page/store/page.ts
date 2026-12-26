// The page's own state, and what the user does on it: which screen, drawer or sheet is open, what is typed, and what they are told.
// All else is the core's, and read from its views.
//
// **Which session and tab are on the screen is the core's, too** (`view.desk`): each page has its own there. So the core knows what
// the user has seen, and a page that shows Now says so (`session.show_none`). To a page that it doesn't know the core gives what the
// machine's own window shows. That is never what the user had here, so this page then says where it was: at first, on Now.

import { createStore, type StoreApi } from "zustand/vanilla";
import type { Core, Runs } from "../../net/core.ts";
import type { Commands, ConversationId, SessionId, StartSize, TabId, Views, Welcome } from "../../net/protocol.ts";
import type { Ended } from "../../net/requests.ts";
import type { Parts } from "../parts.ts";
import { words } from "../words.ts";
import { close, type Asks, type Closes } from "./closing.ts";
import { allOver, isEmpty, newDrafts } from "./drafts.ts";
import type { Space } from "./select.ts";

export type PageName = "now" | "spaces";
export type Drawer = "sessions" | "tabs" | "notices" | "session";
/** What stands over all else and wants an answer. `link`, `copy` and `select`: of a terminal. */
export type Sheet = { readonly is: "closing"; readonly asks: Asks } | { readonly is: "link"; readonly url: string } | { readonly is: "copy"; readonly text: string } | { readonly is: "select"; readonly text: string };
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
  /** The project that is looked into on the page of them. */
  readonly space: Space | null;
  readonly drawer: Drawer | null;
  readonly sheet: Sheet | null;
  readonly hasSidebar: boolean;
  readonly hasInspector: boolean;
  /** Where the user goes now. It shows at once, and until the core has answered. */
  readonly going: { readonly to: Place } | null;
  readonly toasts: readonly Toast[];
}
const BEGINS = { page: "now", space: null, drawer: null, sheet: null, going: { to: null } } as const;
const TOAST_MS = 3500;
const BAD_TOAST_MS = 7000;

export function placeOf({ going }: Ui, { desk, sessions }: Views): Place {
  if (!going) return desk?.session ? { session: desk.session, tab: desk.tab ?? null } : null;
  // (without a tab: the core takes the one that was last on the screen there)
  return going.to && { ...going.to, tab: going.to.tab ?? sessions?.[going.to.session]?.active ?? null };
}

export class Page {
  readonly core: Core;
  readonly parts: Parts;
  readonly ui: StoreApi<Ui> = createStore<Ui>(() => ({ ...BEGINS, isPhone: false, hasSidebar: true, hasInspector: true, toasts: [] }));
  readonly drafts = newDrafts();
  private readonly timers = new Set<number>();
  private readonly offs: (() => void)[];
  private toasts = 0;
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
      core.shown.subscribe(({ welcome, views }, before) => {
        if (!welcome && before.welcome) this.forgets();
        else if (welcome && before.welcome && welcome.store_epoch !== before.welcome.store_epoch) allOver(this.drafts);
        if (welcome && welcome === this.knownBy) this.was = placeOf(this.ui.getState(), views);
      }),
    ];
  }
  dispose(): void {
    this.offs.forEach((off) => off());
    this.timers.forEach((timer) => clearTimeout(timer));
  }
  /** The pairing is gone, and with it all that belonged to it. */
  private forgets(): void {
    [this.knownBy, this.was] = [null, null];
    this.drafts.setState(new Map(), true);
    this.ui.setState(BEGINS);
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
    if (this.core.shown.getState().link.is !== "live") {
      this.wants = { to };
      return;
    }
    const going = { to };
    this.ui.setState({ going, drawer: null, sheet: null });
    await (!to ? this.run("session.show_none", {}) : to.tab ? this.run("tab.focus", { tab: to.tab }) : this.run("session.focus", { session: to.session }));
    // (by now the user can have gone on)
    if (this.ui.getState().going === going) this.ui.setState({ going: null });
  }
  /** `tab`: `null` for the one that was last on the screen there. */
  toSession(session: SessionId, tab: TabId | null = null): void {
    void this.goes({ session, tab });
  }
  toPage(page: PageName, space: Space | null = null): void {
    this.ui.setState({ page, space });
    void this.goes(null);
  }
  opens(drawer: Drawer | null): void {
    this.ui.setState({ drawer });
  }
  asks(sheet: Sheet | null): void {
    this.ui.setState({ sheet });
  }

  // ---- what the user does

  /** Runs a command, and says how it ended unless it is just done. Whoever calls this shows until then that it goes on. */
  async run<C extends Runs>(type: C, args: Commands[C]["arguments"]): Promise<Ended<C>> {
    const ended = await this.core.run(type, args);
    this.tells(ended);
    return ended;
  }
  tells(ended: Ended): void {
    const said = words(ended);
    // (a no is what the user wanted)
    if (said) this.says(said, !(ended.end === "refused" && ended.refusal.code === "declined"));
  }
  /** Goes on with a conversation that isn't open. */
  async resumes(conversation: ConversationId): Promise<void> {
    this.shows(await this.run("session.open", { conversation, size: this.size() }));
  }
  async newShell(session: SessionId): Promise<void> {
    this.shows(await this.run("shell.open", { session, size: this.size() }));
  }
  /** What was opened comes to the front, if the core hasn't put it there. */
  private shows(opened: Ended<"session.open" | "shell.open">): void {
    if (opened.end !== "ok") return;
    this.ui.setState({ drawer: null });
    const { session, tab = null } = opened.reply, { desk } = this.core.shown.getState().views;
    if (desk?.session !== session || (tab && desk.tab !== tab)) this.toSession(session, tab);
  }
  /** The size that a terminal begins with which takes the place of what is on the screen. */
  size(): StartSize {
    const grid = this.parts.gridOf(placeOf(this.ui.getState(), this.core.shown.getState().views)?.tab ?? null);
    return grid ? { pane: grid } : "not_laid_out";
  }
  async closes(it: Closes, decided?: Parameters<typeof close>[2]): Promise<void> {
    this.asks(null);
    const closed = await close(this.core, it, decided);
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
