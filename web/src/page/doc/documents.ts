// All documents that this page has open. They are here and not in the screens, because what was typed can still be on its way
// when its screen is gone. Each document is here once, whichever tabs show it: the core tells a page nothing of its own edits.
//
// They go with the pairing: what was typed for one core and one device is never sent as another.

import { createStore, type StoreApi } from "zustand/vanilla";
import type { Core } from "../../net/core.ts";
import type { DocId, FileArg, TabId } from "../../net/protocol.ts";
import { Document, type Act } from "./document.ts";

export class Documents {
  readonly all: StoreApi<readonly Document[]> = createStore<readonly Document[]>(() => []);
  private readonly core: Core;

  private constructor(core: Core) {
    this.core = core;
    const each = (does: (it: Document) => void) => this.all.getState().forEach(does);
    core.hear("doc.patch", (message) => each((it) => it.patched(message)));
    core.hear("doc.anew", (message) => each((it) => it.patched(message)));
    core.hear("doc.syntax", (message) => each((it) => it.colour(message)));
    core.onLive(() => each((it) => it.comes()));
    core.holdsUnsent(() => this.all.getState().some((it) => it.holds));
    core.shown.subscribe(({ welcome }, before) => {
      if (welcome || !before.welcome) return;
      each((it) => it.goes());
      this.all.setState([], true);
    });
  }
  private static readonly of = new WeakMap<Core, Documents>();
  static get(core: Core): Documents {
    let it = this.of.get(core);
    if (!it) this.of.set(core, (it = new Documents(core)));
    return it;
  }

  /** The one that this tab shows. */
  open(doc: DocId, tab: TabId): Document {
    const { views } = this.core.shown.getState(), shows = views.tabs?.[tab]?.shows, all = this.all.getState();
    const path = views.docs?.[doc]?.path ?? (shows?.kind === "doc" ? shows.path : "");
    // (after a restart the core has read the same file as another document)
    const it = all.find((it) => it.doc === doc) ?? all.find((it) => it.tab === tab && it.path === path && !views.docs?.[it.doc!]);
    if (!it) return this.makes(doc, tab, path);
    it.path = path;
    return it;
  }
  /** One to read that no tab has to show: among the files, or beside its changes. `path`: as the core named it there. */
  reads(path: FileArg): Document {
    const { views } = this.core.shown.getState(), all = this.all.getState();
    const known = Object.values(views.docs ?? {}).find((row) => row?.path === path)?.doc ?? null;
    return all.find((it) => (known ? it.doc === known : it.path === path && !it.tab)) ?? this.makes(known, null, path);
  }
  private makes(doc: DocId | null, tab: TabId | null, path: FileArg): Document {
    const made: Document = new Document(this.core, doc, tab, path, (isAttached) => {
      const others = this.all.getState().filter((it) => it !== made);
      this.all.setState(others, true);
      // (that ends it for the whole page. A tab can have opened it while the core hadn't said yet which one a path is)
      if (isAttached && !others.some((it) => it.doc === made.doc)) void this.core.run("doc.close", { doc: made.doc!, which: { all: true } });
    });
    this.all.setState([...this.all.getState(), made], true);
    return made;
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
    return this.all.getState().find((it) => it.tab === tab)?.editor?.(act) ?? false;
  }
}
