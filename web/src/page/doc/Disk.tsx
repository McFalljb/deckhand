// A document beside another text: its file, when another program has changed that, or the last commit. What is on disk is only ever
// written over or taken by somebody who saw it: by its hash, or because nothing is there, and by the revision that would be lost.

import { useEffect, useMemo, useRef, useState } from "preact/hooks";
import type { Core } from "../../net/core.ts";
import { textOf } from "../../net/frames.ts";
import type { CompareWith, Count, DocRow, OnDisk } from "../../net/protocol.ts";
import { DiffView } from "../../views/Diff.tsx";
import { lineDifference } from "./difference.ts";
import { isUnsaved, type Document } from "./document.ts";
import { shown, taken } from "./text.ts";
import { useCan, useStore } from "./use.ts";
import { named, words } from "./words.ts";

/** What the core has beside the document. */
type Other = { readonly is: "text"; readonly text: string; readonly there: OnDisk } | { readonly is: "problem"; readonly words: string };

async function other(core: Core, file: Document, which: CompareWith): Promise<Other> {
  const ended = await core.run("doc.compare", { doc: file.doc!, with: which });
  if (ended.end !== "ok") return { is: "problem", words: words(ended) ?? "There is nothing to compare." };
  const text = await core.payload(ended.reply.text);
  if (text.end !== "whole") return { is: "problem", words: "The other text didn't arrive." };
  return { is: "text", text: taken(textOf(text.bytes)), there: { kind: "file", hash: ended.reply.text.hash } };
}
/** That text, once it was asked for, and as it was when it was asked for last. An answer to what was asked before changes nothing. */
function useOther(core: Core, file: Document, which: CompareWith): readonly [Other | null, () => void, () => void] {
  const [is, set] = useState<Other | null>(null), last = useRef(0);
  const asks = () => {
    const no = ++last.current;
    void other(core, file, which).then((it) => no === last.current && set(it));
  };
  const drops = () => (last.current++, set(null));
  useEffect(() => drops, [core, file, which]);
  return [is, asks, drops];
}

export function OtherOnDisk({ core, file, row, isLive }: { core: Core; file: Document; row: DocRow; isLive: boolean }) {
  /** The user is asked whether to lose this revision. */
  const [losing, asks] = useState<Count | null>(null);
  const [disk, compares, closes] = useOther(core, file, "disk"), holds = useStore(file.state, () => file.holds);
  const mayCompare = useCan(core, "doc.compare"), mayReload = useCan(core, "doc.reload"), mayKeep = useCan(core, "doc.keep"), maySave = useCan(core, "doc.save") && !row.readonly;
  const isGone = row.disk === "missing", unsaved = isUnsaved(row) || holds;
  const reload = async () => {
    // (what is asked about is all that was typed)
    if (!unsaved) return file.reload(undefined);
    if (await file.settled()) asks(file.state.getState().layers?.rev ?? null);
  };
  const over = (there: OnDisk) => (closes(), file.save(there));
  const button = (name: string, does: () => void, look = "") => <button type="button" class={`ed-btn ${look}`} disabled={!isLive} onClick={does}>{name}</button>;
  return (
    <>
      <div class="ed-conflict" role="alert">
        <span class="ed-grow">{isGone ? "The file isn't there any more." : unsaved ? "The file changed on disk while you have unsaved edits." : "The file changed on disk."}</span>
        {!isGone && mayCompare ? button("Compare", compares) : null}
        {!isGone && mayReload ? button("Reload", () => void reload()) : null}
        {!isGone && mayKeep ? button("Keep mine", () => file.keep()) : null}
        {isGone && maySave ? button("Write it again", () => over({ kind: "nothing" })) : null}
      </div>
      {losing === null ? null : (
        <div class="ed-conflict ed-reload-confirm" role="alertdialog" aria-label="Confirm reload">
          <span class="ed-grow">Your changes that aren't saved would be lost.</span>
          {button("Discard and reload", () => (asks(null), file.reload(losing)), "danger")}
          <button type="button" class="ed-btn" onClick={() => asks(null)}>Cancel</button>
        </div>
      )}
      {disk ? (
        <div class="ed-compare">
          <Beside file={file} other={disk}>
            {(isNow) => (
              <div class="ed-editor-bar">
                <span class="ed-grow">Disk (−) and your version (+)</span>
                {disk.is === "text" && maySave ? button("Write mine over it", () => isNow() && over(disk.there), "danger") : null}
                <button type="button" class="ed-btn" onClick={closes}>Close compare</button>
              </div>
            )}
          </Beside>
        </div>
      ) : null}
    </>
  );
}
/** The two, line by line, and always the text that the document has now. `isNow`: nothing was written since this was drawn. */
function Beside({ file, other, children }: { file: Document; other: Other; children?: (isNow: () => boolean) => preact.ComponentChildren }) {
  const text = useStore(file.state, (it) => it.layers?.text ?? "");
  return (
    <>
      {children?.(() => file.state.getState().layers?.text === text)}
      {other.is === "text" ? <TwoTexts one={other.text} two={text} path={file.path} /> : <p class="ed-editor-error">{other.words}</p>}
    </>
  );
}
function TwoTexts({ one, two, path }: { one: string; two: string; path: string }) {
  const { lines, isCut } = useMemo(() => lineDifference(shown(one), shown(two)), [one, two]), files = useMemo(() => [{ path: named(path), lines }], [path, lines]);
  return (
    <>
      <DiffView files={files} />
      {isCut ? <p class="ed-empty">There is more than these {lines.length} lines.</p> : null}
    </>
  );
}

/** A tab that compares a document with something else, and nothing more. */
export function Comparison({ core, file, other: which, isLive }: { core: Core; file: Document; other: CompareWith; isLive: boolean }) {
  const [is, asks] = useOther(core, file, which);
  useEffect(() => void (isLive && asks()), [core, file, which, isLive]);
  return <div class="min-h-0 flex-1 overflow-auto p-2">{is ? <Beside file={file} other={is} /> : <p class="ed-empty">Comparing…</p>}</div>;
}

/** Nobody can tell whether all that was typed is in the core's text, or where it belongs there. */
export function BothTexts({ file, theirs, mine }: { file: Document; theirs: string; mine: string }) {
  return (
    <div class="flex min-h-0 flex-1 flex-col" role="alertdialog" aria-label="Two texts">
      <div class="ed-conflict">
        <span class="ed-grow">Nobody can tell whether all that you typed arrived, or where it belongs in Deckhand's text. Here is that (−) and yours (+).</span>
        <button type="button" class="ed-btn" onClick={() => file.chooses(true)}>Take mine</button>
        <button type="button" class="ed-btn" onClick={() => file.chooses(false)}>Take Deckhand's</button>
      </div>
      <div class="min-h-0 flex-1 overflow-auto p-2">
        <TwoTexts one={theirs} two={mine} path={file.path} />
      </div>
    </div>
  );
}
