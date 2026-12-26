// The parts of the page that are built by themselves, and what the screens around them give each of them.

import type { JSX } from "preact";
import type { Core } from "../net/core.ts";
import type { DocId, Grid, TabId } from "../net/protocol.ts";

export interface Parts {
  /** What a tab shows of a file: the editor, or the text to read. `doc`: as the row of the tab has it, or doesn't yet. */
  Document(props: { core: Core; tab: TabId; doc: DocId | undefined; isPhone: boolean }): JSX.Element | null;
  Terminal(props: { core: Core; tab: TabId; isShown: boolean }): JSX.Element | null;
  /** The size that a new shell gets, which the user will see in place of this tab. */
  gridOf(tab: TabId | null): Grid | null;
  /** How large the letters of terminals are, as this browser keeps it. */
  fontSize(): number;
  setFontSize(px: number): void;
}
