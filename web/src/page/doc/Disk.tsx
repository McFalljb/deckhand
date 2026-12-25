// A document beside its file: when another program has changed that, and to compare the two. What is there is only ever written
// over or taken by somebody who saw it: by its hash, or because nothing is there, and by the revision that would be lost.

import { useEffect, useState } from "preact/hooks";
import type { Core } from "../../net/core.ts";
import { textOf } from "../../net/frames.ts";
import type { CompareWith, Count, DocRow, OnDisk } from "../../net/protocol.ts";
import { DiffView } from "../../views/Diff.tsx";
import { lineDifference, type DiffLine } from "./difference.ts";
import { isUnsaved, type Document } from "./document.ts";
import { shown } from "./text.ts";
import { words } from "./words.ts";

/** What was found when the two were compared. */
type Compared = { readonly is: "both"; readonly lines: DiffLine[]; readonly there: OnDisk } | { readonly is: "problem"; readonly words: string };

async function compare(core: Core, file: Document, other: CompareWith): Promise<Compared> {
  const ended = await core.run("doc.compare", { doc: file.doc!, with: other });
  if (ended.end !== "ok") return { is: "problem", words: words(ended) ?? "There is nothing to compare." };
  const text = await core.payload(ended.reply.text);
  if (text.end !== "whole") return { is: "problem", words: "The other text didn't arrive." };
  const mine = file.state.getState().layers?.text ?? "";
  return { is: "both", lines: lineDifference(shown(textOf(text.bytes)), shown(mine)), there: { kind: "file", hash: ended.reply.text.hash } };
}

export function OtherOnDisk({ core, file, row, isLive }: { core: Core; file: Document; row: DocRow; isLive: boolean }) {
  /** The user is asked whether to lose this revision. */
  const [losing, asks] = useState<Count | null>(null);
  const [compared, setCompared] = useState<Compared | null>(null);
  const isGone = row.disk === "missing", unsaved = isUnsaved(row) || file.holds;
  const reload = async () => {
    // (what is asked about is all that was typed)
    if (!unsaved) return file.reload(undefined);
    if (await file.settled()) asks(file.state.getState().layers!.rev);
  };
  const over = (there: OnDisk) => {
    setCompared(null);
    file.save(there);
  };
  const button = (name: string, does: () => void, look = "") => <button type="button" class={`ed-btn ${look}`} disabled={!isLive} onClick={does}>{name}</button>;
  return (
    <>
      <div class="ed-conflict" role="alert">
        <span class="ed-grow">{isGone ? "The file isn't there any more." : unsaved ? "The file changed on disk while you have unsaved edits." : "The file changed on disk."}</span>
        {!isGone && core.can("doc.compare") ? button("Compare", () => void compare(core, file, "disk").then(setCompared)) : null}
        {!isGone && core.can("doc.reload") ? button("Reload", () => void reload()) : null}
        {!isGone && core.can("doc.keep") ? button("Keep mine", () => file.keep()) : null}
        {isGone && core.can("doc.save") && !row.readonly ? button("Write it again", () => over({ kind: "nothing" })) : null}
      </div>
      {losing === null ? null : (
        <div class="ed-conflict ed-reload-confirm" role="alertdialog" aria-label="Confirm reload">
          <span class="ed-grow">Your changes that aren't saved would be lost.</span>
          {button("Discard and reload", () => (asks(null), file.reload(losing)), "danger")}
          <button type="button" class="ed-btn" onClick={() => asks(null)}>Cancel</button>
        </div>
      )}
      {compared ? (
        <div class="ed-compare">
          <div class="ed-editor-bar">
            <span class="ed-grow">Disk (−) and your version (+)</span>
            {compared.is === "both" && core.can("doc.save") && !row.readonly ? button("Write mine over it", () => over(compared.there), "danger") : null}
            <button type="button" class="ed-btn" onClick={() => setCompared(null)}>Close compare</button>
          </div>
          <Lines of={compared} path={row.path} />
        </div>
      ) : null}
    </>
  );
}
const Lines = ({ of, path }: { of: Compared; path: string }) => (of.is === "both" ? <DiffView files={[{ path, lines: of.lines }]} /> : <p class="ed-editor-error">{of.words}</p>);

/** A tab that compares a document with something else, and nothing more. */
export function Comparison({ core, file, other, path, isLive }: { core: Core; file: Document; other: CompareWith; path: string; isLive: boolean }) {
  const [compared, setCompared] = useState<Compared | null>(null);
  useEffect(() => {
    if (!isLive) return;
    let isHere = true;
    void compare(core, file, other).then((it) => isHere && setCompared(it));
    return () => void (isHere = false);
  }, [core, file, other, isLive]);
  return <div class="min-h-0 flex-1 overflow-auto p-2">{compared ? <Lines of={compared} path={path} /> : <p class="ed-empty">Comparing…</p>}</div>;
}

/** Nobody can tell whether the last batch is in the core's text. */
export function BothTexts({ file, theirs, mine, path }: { file: Document; theirs: string; mine: string; path: string }) {
  return (
    <div class="flex min-h-0 flex-1 flex-col" role="alertdialog" aria-label="Two texts">
      <div class="ed-conflict">
        <span class="ed-grow">The link was lost, and nobody can tell whether your last edit arrived. Here is Deckhand's text (−) and yours (+).</span>
        <button type="button" class="ed-btn" onClick={() => file.chooses(true)}>Take mine</button>
        <button type="button" class="ed-btn" onClick={() => file.chooses(false)}>Take Deckhand's</button>
      </div>
      <div class="min-h-0 flex-1 overflow-auto p-2">
        <DiffView files={[{ path, lines: lineDifference(shown(theirs), shown(mine)) }]} />
      </div>
    </div>
  );
}
