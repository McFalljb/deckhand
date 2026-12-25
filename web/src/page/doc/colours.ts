// The colours of a text: one number for each of its units. The core colours its own text at a revision, and says after an edit
// only which part of them is another one. What the user sees has more in it, so the colours are moved along with every edit, like
// a caret. What is new has none until the core has seen it.

import type { Count, DocSyntax } from "../../net/protocol.ts";
import { grows, type Edits } from "./edits.ts";
import { isBatch, type Layers } from "./layers.ts";

/** Those of the core's text at `rev`, as it said them last. What it says next can be a part of these, so they are kept as they
 *  are, also when the text has gone on. `null`: that text has none. */
export interface Colours {
  readonly rev: Count;
  readonly tokens: Uint8Array | null;
}
/** A text of more units than this isn't coloured. */
export const COLOURED_MAX = 512 << 10;

/** What the core says, after what it had said. It is `before` if it is older than that, or a part of others. */
export function said(before: Colours | null, { rev, runs, splice }: DocSyntax): Colours | null {
  if (before && rev < before.rev) return before;
  if (!runs) return { rev, tokens: null };
  let base: Uint8Array = new Uint8Array(), at = 0, to = 0;
  if (splice) {
    if (!before?.tokens || before.rev !== splice.base || splice.at + splice.delete > before.tokens.length) return before;
    [base, at, to] = [before.tokens, splice.at, splice.at + splice.delete];
  }
  const size = runs.reduce((n, run) => n + (run >>> 4), base.length - (to - at));
  if (size > COLOURED_MAX) return { rev, tokens: null };
  const tokens = new Uint8Array(size);
  tokens.set(base.subarray(0, at));
  for (const run of runs) tokens.fill(run & 15, at, (at += run >>> 4));
  tokens.set(base.subarray(to), at);
  return { rev, tokens };
}

export function after(tokens: Uint8Array, edits: Edits): Uint8Array | null {
  const size = edits.reduce((n, edit) => n + grows(edit), tokens.length);
  if (size > COLOURED_MAX) return null;
  const out = new Uint8Array(size);
  let from = 0, at = 0;
  for (const edit of edits) {
    out.set(tokens.subarray(from, edit.at), at);
    at += edit.at - from + edit.insert.length;
    from = edit.at + edit.delete;
  }
  out.set(tokens.subarray(from), at);
  return out;
}
/** Those of all that the user sees. `null`: these are of another text. */
export function over({ rev, tokens }: Colours, layers: Layers): Uint8Array | null {
  if (rev !== layers.rev || tokens?.length !== layers.core.length) return null;
  return layers.list.filter(isBatch).reduce<Uint8Array | null>((all, { edits }) => all && after(all, edits), tokens);
}
