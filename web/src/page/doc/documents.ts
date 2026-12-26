// All documents that this page has open. They are here and not in the screens, because what was typed can still be on its way
// when its screen is gone. Each document of the core is here once, whoever shows it: the core tells a page nothing of its own edits.
//
// They go with the pairing: what was typed for one core and one device is never sent as another.

import { createStore, type StoreApi } from "zustand/vanilla";
import type { Core } from "../../net/core.ts";
import type { DocId, FileArg, TabId } from "../../net/protocol.ts";
import { Document, isDraft, type Act, type Others } from "./document.ts";

/** A browser gets a handle for each file in a folder that it may be shown, and that is always the same file. Of all others it gets
 *  no more than the name. */
const isWhole = (path: FileArg): boolean => /^@[0-9a-f]{32}\//.test(path);

export class Documents {
  readonly all: StoreApi<readonly Document[]> = createStore<readonly Document[]>(() => []);
  private readonly core: Core;
  private readonly others: Others;

  private constructor(core: Core) {
    this.core = core;
    this.others = { gone: (it, closes) => this.gone(it, closes), sameAs: (it) => this.find((other) => other !== it && other.doc === it.doc), next: (it) => this.next(it) };
    const each = (does: (it: Document) => void) => this.all.getState().forEach(does);
    core.hear("doc.patch", (message) => each((it) => it.hears(message)));
    core.hear("doc.anew", (message) => each((it) => it.hears(message)));
    core.hear("doc.syntax", (message) => each((it) => it.hears(message)));
    core.onLive(() => each((it) => it.comes()));
    core.holdsUnsent(() => this.all.getState().some((it) => it.holds));
    core.shown.subscribe(({ welcome, views }, before) => {
      // (an id is counted by the core's store. This comes before the views of another one, and before anything is sent there)
      if (welcome && before.welcome && welcome.store_epoch !== before.welcome.store_epoch) each((it) => it.ends());
      if (views !== before.views) each((it) => it.looks());
      if (welcome || !before.welcome) return;
      const all = this.all.getState();
      this.all.setState([], true);
      all.forEach((it) => it.goes());
    });
  }
  private static readonly of = new WeakMap<Core, Documents>();
  static get(core: Core): Documents {
    let it = this.of.get(core);
    if (!it) this.of.set(core, (it = new Documents(core)));
    return it;
  }

  /** The one that this tab shows. `doc`: as the tab's row has it. It has none while the core hasn't opened the file. */
  open(doc: DocId | undefined, tab: TabId): Document {
    const path = this.shownIn(tab) ?? "", rows = this.core.shown.getState().views.docs;
    // (once the core was started anew, the one that was here goes on as another one, by itself and with its text)
    const isNew = (it: Document) => it.doc === null && !it.state.getState().isOver;
    const goesOn = (it: Document) => it.tab === tab && it.path === path && !rows?.[it.doc!] && (isNew(it) || (isWhole(path) && !isDraft(it)));
    return this.find(goesOn) ?? this.find((it) => it.doc !== null && it.doc === doc) ?? this.makes(doc ?? null, tab, rows?.[doc!]?.path ?? path);
  }
  /** One to read that no tab has to show: among the files, or beside its changes. `path`: as the core named it there. */
  reads(path: FileArg): Document {
    const doc = this.at(path);
    return this.find((it) => !isDraft(it) && (doc ? it.doc === doc : it.path === path && !it.tab)) ?? this.makes(doc, null, path);
  }
  private next(it: Document): Document | null {
    const { path, tab, isEditor } = it, doc = this.at(path);
    if (!isWhole(path)) return null;
    // (one that is over itself could take this one for the same)
    const known = this.find((other) => !other.state.getState().isOver && (doc ? other.doc === doc : other.path === path));
    return known ?? Object.assign(this.makes(doc, tab && this.shownIn(tab) === path ? tab : null, path), { isEditor });
  }
  private find(is: (it: Document) => boolean): Document | undefined {
    return this.all.getState().find(is);
  }
  /** Which document this file is, if it is open. */
  private at(path: FileArg): DocId | null {
    return Object.values(this.core.shown.getState().views.docs ?? {}).find((row) => row?.path === path)?.doc ?? null;
  }
  private shownIn(tab: TabId): FileArg | null {
    const shows = this.core.shown.getState().views.tabs?.[tab]?.shows;
    return shows?.kind === "doc" ? shows.path : null;
  }
  private makes(doc: DocId | null, tab: TabId | null, path: FileArg): Document {
    const made = new Document(this.core, doc, tab, path, this.others);
    this.all.setState([...this.all.getState(), made], true);
    return made;
  }
  private gone(it: Document, closes: boolean): void {
    const others = this.all.getState().filter((other) => other !== it);
    this.all.setState(others, true);
    if (!closes) return;
    void this.core.run("doc.close", { doc: it.doc!, which: { all: true } }, { link: this.core.shown.getState().link.no });
    // (that ends it for the whole page. One of which the core hasn't said yet which it is could be the same)
    others.forEach((other) => other.doc === null && other.comes());
  }
  /** Once all that was typed in this tab is in the core's text. `false`: some of it couldn't be sent. Before a tab is closed,
   *  and before anything else that goes by a document's text. */
  async settled(tab: TabId): Promise<boolean> {
    const shows = this.core.shown.getState().views.tabs?.[tab]?.shows, doc = shows?.kind === "doc" ? shows.doc : undefined;
    // (another tab can have shown the same one last)
    const all = this.all.getState().filter((it) => it.tab === tab || (doc && it.doc === doc));
    return (await Promise.all(all.map((it) => it.settled()))).every(Boolean);
  }
  /** For the palette, once it is closed. `false`: this tab shows no editor. */
  does(tab: TabId, act: Act): boolean {
    return this.find((it) => it.tab === tab && it.editor !== null)?.editor!(act) ?? false;
  }
}
