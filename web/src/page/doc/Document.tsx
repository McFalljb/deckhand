// What a tab shows of a file: the editor, the text to read, or the text beside another one. The document itself lives in
// `documents.ts`, and longer than this.

import type { ComponentChildren } from "preact";
import { useLayoutEffect, useMemo } from "preact/hooks";
import type { Core } from "../../net/core.ts";
import type { FileArg } from "../../net/protocol.ts";
import type { Parts } from "../parts.ts";
import { BothTexts, Comparison } from "./Disk.tsx";
import { isDraft, says, type Document as File } from "./document.ts";
import { Documents } from "./documents.ts";
import { Editor } from "./Editor.tsx";
import { Reader } from "./Reader.tsx";
import { shown } from "./text.ts";
import { useMayEver, useStore } from "../use.ts";
import { named } from "../words.ts";

/** The document that is shown, as this tab does or to read it, and what it has. It can go on as another one. */
function useFile(docs: Documents, opened: File, tab: Parameters<File["enters"]>[0], isEditor: boolean) {
  const all = useStore(docs.all, (it) => it), file = opened.now, { state } = file;
  const layers = useStore(state, (it) => it.layers), mine = useStore(state, (it) => it.mine), problem = useStore(state, says);
  useLayoutEffect(() => file.enters(tab, isEditor), [file, tab, isEditor]);
  return { all, file, layers, mine, problem };
}

export const Document: Parts["Document"] = ({ core, tab, doc, isPhone }) => {
  const store = useStore(core.shown, (it) => it.welcome?.store_epoch), isLive = useStore(core.shown, (it) => it.link.is === "live");
  const shows = useStore(core.shown, (it) => it.views.tabs?.[tab]?.shows), path = shows?.kind === "doc" ? shows.path : null, docs = Documents.get(core);
  const other = shows?.kind === "doc" && shows.view === "diff" ? (shows.compared_with ?? "head") : null;
  const isEditor = !isPhone && !other && !(shows?.kind === "doc" && shows.view !== "editor");
  // (after another pairing it is another one, and with another store the same id can be another file's)
  const { all, file, layers, mine, problem } = useFile(docs, useMemo(() => docs.open(doc, tab), [docs, doc, tab, path, store]), tab, isEditor);
  useStore(core.shown, (it) => it.views.docs?.[file.doc!]);
  const { row } = file;
  return (
    <div class="flex min-h-0 min-w-0 flex-1 flex-col">
      {problem ? <Problem file={file} words={problem} isLive={isLive} /> : null}
      {all.map((it) => (it.tab === tab && it !== file ? <Draft key={it.key} core={core} file={it} into={file} isLive={isLive} /> : null))}
      {!layers ? (problem ? null : <p class="ed-empty">Opening…</p>)
        : mine !== null ? <BothTexts file={file} theirs={layers.text} mine={mine} />
        : other ? <Comparison core={core} file={file} other={other} isLive={isLive} />
        : isEditor && row ? <Editor key={file.key} core={core} file={file} row={row} isLive={isLive} />
        : <Reader core={core} file={file} path={file.path} />}
    </div>
  );
};
/** A file to read that no tab has to show: among the files. */
export function FileToRead({ core, path }: { core: Core; path: FileArg }) {
  const isPaired = useStore(core.shown, (it) => it.welcome !== null), isLive = useStore(core.shown, (it) => it.link.is === "live");
  const docs = Documents.get(core), { file, layers, problem } = useFile(docs, useMemo(() => docs.reads(path), [docs, path, isPaired]), null, false);
  return (
    <div class="flex min-h-0 min-w-0 flex-1 flex-col">
      {problem ? <Problem file={file} words={problem} isLive={isLive} /> : null}
      {layers ? <Reader core={core} file={file} path={path} /> : problem ? null : <p class="ed-empty">Opening…</p>}
    </div>
  );
}
/** A file edited inline without its own tab (e.g. project instruction files in Atlas Library), owned by `Documents`. */
export function FileToEdit({ core, path, onLostProblem }: { core: Core; path: FileArg; onLostProblem?: (problem: string) => void }) {
  const store = useStore(core.shown, (it) => it.welcome?.store_epoch), isPaired = useStore(core.shown, (it) => it.welcome !== null), isLive = useStore(core.shown, (it) => it.link.is === "live");
  const docs = Documents.get(core);
  const { file, layers, mine, problem } = useFile(docs, useMemo(() => docs.reads(path), [docs, path, store, isPaired]), null, true);
  if (onLostProblem) file.onLostProblem = onLostProblem;
  const docRow = useStore(core.shown, (it) => it.views.docs?.[file.doc!]);
  const row = docRow ?? file.fallbackRow();
  return (
    <div class="flex min-h-0 min-w-0 flex-1 flex-col">
      {problem ? <Problem file={file} words={problem} isLive={isLive} /> : null}
      {!layers ? (problem ? null : <p class="ed-empty">Opening…</p>)
        : mine !== null ? <BothTexts file={file} theirs={layers.text} mine={mine} />
        : row ? <Editor key={file.key} core={core} file={file} row={row} isLive={isLive} />
        : <Reader core={core} file={file} path={file.path} />}
    </div>
  );
}
function Problem({ file, words, isLive }: { file: File; words: string; isLive: boolean }) {
  const { isStuck, isParked } = useStore(file.state, (it) => it), holds = useStore(file.state, () => file.holds);
  return (
    <div class="ed-editor-error flex flex-wrap items-center gap-2" role="alert">
      <span class="ed-grow">{words}{(isStuck || isParked) && holds ? " What you typed is still here, and isn't in Deckhand yet." : ""}</span>
      {isStuck || isParked ? <button type="button" class="ed-btn" disabled={!isLive} onClick={() => file.retry()}>{isStuck ? "Try again" : "Send it"}</button> : null}
    </div>
  );
}

/** What was typed in a file that Deckhand has opened anew since then, or closed: beside what its tab shows now. */
function Draft({ core, file, into, isLive }: { core: Core; file: File; into: File; isLive: boolean }) {
  const isIt = useStore(file.state, () => isDraft(file) && file.holds), mayEdit = useMayEver(core, "doc.edit") && !into.row?.readonly;
  const isReady = useStore(into.state, ({ layers }) => layers !== null && !into.holds);
  useLayoutEffect(() => (isIt ? file.enters(file.tab, false) : undefined), [file, isIt]);
  if (!isIt) return null;
  return (
    <Kept file={file}>
      {mayEdit ? <button type="button" class="ed-btn" disabled={!isLive || !isReady} onClick={() => void file.goesInto(into, true)}>Put it into this one</button> : null}
    </Kept>
  );
}
/** What was typed and isn't in Deckhand, or nobody can tell, if no tab on the screen says so. For the frame of the page: nothing
 *  else on it shows these. */
export function Unsent({ core }: { core: Core }) {
  const all = useStore(Documents.get(core).all, (it) => it);
  return <>{all.map((file) => <Left key={file.key} file={file} />)}</>;
}
function Left({ file }: { file: File }) {
  const { isShown, isStuck, isParked, mine } = useStore(file.state, (it) => it);
  return !isShown && file.holds && (isStuck || isParked || mine !== null) ? <Kept file={file} /> : null;
}
function Kept({ file, children }: { file: File; children?: ComponentChildren }) {
  const state = useStore(file.state, (it) => it), { mine, layers } = state, text = mine ?? layers?.text ?? "", name = named(file.path);
  return (
    <div class="flex flex-col gap-2 p-3" role="alertdialog" aria-label={`Unsent text of ${name}`}>
      <p>{name}: {says(state)} {mine === null ? "Not all that you typed in it is in Deckhand." : "Nobody can tell whether all that you typed in it is in Deckhand."} Copy here what you need.</p>
      <textarea class="ed-code min-h-32 border border-default" readOnly aria-label={`Your text of ${name}`} value={shown(text)} />
      <div class="flex flex-wrap gap-2">
        {children}
        <button type="button" class="ed-btn" onClick={() => file.drops()}>I don't need it</button>
      </div>
    </div>
  );
}
