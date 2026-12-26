// The editor of a document: what stands around its text. Save, find, wrapping, where the caret is, and undo by the keys.

import { useLayoutEffect, useMemo, useRef, useState } from "preact/hooks";
import type { Core } from "../../net/core.ts";
import type { DocRow } from "../../net/protocol.ts";
import { OtherOnDisk } from "./Disk.tsx";
import { isUnsaved, type Document } from "./document.ts";
import { Field, type InField } from "./Field.tsx";
import { Find, nextOf, places } from "./Find.tsx";
import { Lines, shown } from "./text.ts";
import { useCan, useMayEver, useStore } from "../use.ts";
import { named } from "../words.ts";

/** Below this, long lines wrap by themselves: 80 letters and the numbers beside them. */
const NARROW = 672;

export function Editor({ core, file, row, isLive }: { core: Core; file: Document; row: DocRow; isLive: boolean }) {
  const text = useStore(file.state, (it) => it.layers?.text ?? ""), holds = useStore(file.state, () => file.holds), lines = useMemo(() => new Lines(shown(text)), [text]);
  const editor = useRef<HTMLDivElement>(null), field = useRef<InField>(null);
  const [finds, setFinds] = useState<string | null>(null), [asked, asks] = useState(0);
  const [isNarrow, setNarrow] = useState(false), [chosen, chooses] = useState<boolean | null>(null);
  const wraps = chosen ?? isNarrow, found = useMemo(() => places(lines.text, finds ?? ""), [lines, finds]);
  const mayEdit = useMayEver(core, "doc.edit"), mayEverSave = useMayEver(core, "doc.save"), maySaveNow = useCan(core, "doc.save");
  const isReadonly = row.readonly || !mayEdit, unsaved = isUnsaved(row) || holds, maySave = maySaveNow && !row.readonly;

  useLayoutEffect(() => {
    const observer = new ResizeObserver(([it]) => setNarrow(it.contentRect.width < NARROW));
    observer.observe(editor.current!);
    return () => observer.disconnect();
  }, []);
  const opensFind = () => (setFinds((now) => now ?? ""), asks((n) => n + 1));
  useLayoutEffect(() => {
    file.editor = (act) => {
      if (act === "find") opensFind();
      else if (act === "wrap") chooses(!wraps);
      else {
        if (act.line < 1 || act.line > lines.count) return false;
        const at = lines.from(act.line - 1);
        field.current!.focus();
        field.current!.selects(at, at);
      }
      return true;
    };
    return () => void (file.editor = null);
  });

  const goes = (back: boolean) => {
    const { from, to } = field.current!.selection, at = nextOf(found, from, to, back);
    if (at !== undefined) field.current!.selects(at, at + finds!.length);
  };
  const closes = () => {
    setFinds(null);
    field.current!.focus();
  };
  const key = (event: KeyboardEvent) => {
    const does = { s: () => maySave && file.save(), f: opensFind, z: () => file.undo(), Z: () => file.redo(), y: () => file.redo() }[chord(event)];
    if (event.isComposing || !does) return;
    event.preventDefault();
    if (chord(event) === "s" || chord(event) === "f" || !isReadonly) does();
  };
  return (
    <div class="ed-editor" ref={editor} onKeyDown={key}>
      <div class="ed-editor-bar" role="toolbar" aria-label={`Edit ${named(row.path)}`}>
        {unsaved ? <span class="ed-dirty" role="status" aria-label="Unsaved changes" title="Unsaved changes">●</span> : null}
        {isReadonly ? <span class="ed-badge-ro">Read only</span> : null}
        <span class="ed-grow" />
        <button type="button" class="ed-btn" aria-pressed={wraps} onClick={() => chooses(!wraps)}>Wrap</button>
        <button type="button" class="ed-btn" onClick={opensFind}>Find</button>
        {mayEverSave && !row.readonly ? <button type="button" class="ed-btn primary" disabled={!unsaved || !maySave} onClick={() => file.save()}>Save</button> : null}
      </div>
      {row.disk === "same" ? null : <OtherOnDisk key={row.disk} core={core} file={file} row={row} isLive={isLive} />}
      {finds === null ? null : <Find text={finds} asked={asked} found={found.length} looksFor={setFinds} goes={goes} closes={closes} />}
      <Field file={file} text={text} lines={lines} isReadonly={isReadonly} wraps={wraps} label={named(row.path)} field={field} />
      <Status file={file} lines={lines} row={row} />
    </div>
  );
}
function Status({ file, lines, row }: { file: Document; lines: Lines; row: DocRow }) {
  const { to } = useStore(file.state, (it) => it.selection), isPlain = useStore(file.state, (it) => it.isPlain), line = lines.of(to);
  const says = [`Ln ${line + 1}, Col ${[...lines.text.slice(lines.from(line), to)].length + 1}`, row.line_end === "crlf" ? "CRLF" : "LF", row.language, "UTF-8", isPlain && lines.text ? "Colours off" : undefined];
  return <div class="ed-editor-status">{says.filter(Boolean).join(" · ")}</div>;
}

/** The key that is pressed with ⌘, or Ctrl where there is none. A capital one: with Shift. */
function chord(event: KeyboardEvent): string {
  const isApple = /Mac|iPhone|iPad/.test(navigator.platform);
  if (!(isApple ? event.metaKey : event.ctrlKey) || event.altKey || event.key.length !== 1) return "";
  return event.shiftKey ? event.key.toUpperCase() : event.key.toLowerCase();
}
