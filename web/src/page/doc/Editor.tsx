// The editor of a document: what stands around its text. Save, find, wrapping, where the caret is, and undo by the keys.

import { useLayoutEffect, useMemo, useRef, useState } from "preact/hooks";
import type { Core } from "../../net/core.ts";
import type { DocRow } from "../../net/protocol.ts";
import { OtherOnDisk } from "./Disk.tsx";
import { isUnsaved, type Document } from "./document.ts";
import { Field, type InField } from "./Field.tsx";
import { Find, nextOf, places } from "./Find.tsx";
import { shown } from "./text.ts";
import { useStore } from "./use.ts";

/** Below this, long lines wrap by themselves: 80 letters and the numbers beside them. */
const NARROW = 672;

export function Editor({ core, file, row, isLive }: { core: Core; file: Document; row: DocRow; isLive: boolean }) {
  const text = useStore(file.state, (it) => it.layers!.text), holds = useStore(file.state, () => file.holds);
  const editor = useRef<HTMLDivElement>(null), field = useRef<InField>(null);
  const [finds, setFinds] = useState<string | null>(null);
  const [isNarrow, setNarrow] = useState(false), [chosen, chooses] = useState<boolean | null>(null);
  const wraps = chosen ?? isNarrow, found = useMemo(() => places(shown(text), finds ?? ""), [text, finds]);
  const isReadonly = row.readonly || !mayEver(core, "doc.edit"), unsaved = isUnsaved(row) || holds, maySave = isLive && core.can("doc.save") && !row.readonly;

  useLayoutEffect(() => {
    const observer = new ResizeObserver(([it]) => setNarrow(it.contentRect.width < NARROW));
    observer.observe(editor.current!);
    return () => observer.disconnect();
  }, []);
  useLayoutEffect(() => {
    file.editor = (act) => {
      if (act === "find") setFinds((now) => now ?? "");
      else if (act === "wrap") chooses(!wraps);
      else {
        const lines = text.split(/[\n\r\udc0d]/u);
        if (act.line < 1 || act.line > lines.length) return false;
        const at = lines.slice(0, act.line - 1).reduce((n, line) => n + line.length + 1, 0);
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
    const does = { s: () => maySave && file.save(), f: () => setFinds(finds ?? ""), z: () => file.undo(), Z: () => file.redo(), y: () => file.redo() }[chord(event)];
    if (event.isComposing || !does) return;
    event.preventDefault();
    if (chord(event) === "s" || chord(event) === "f" || !isReadonly) does();
  };
  return (
    <div class="ed-editor" ref={editor} onKeyDown={key}>
      <div class="ed-editor-bar" role="toolbar" aria-label={`Edit ${row.path}`}>
        {unsaved ? <span class="ed-dirty" role="status" aria-label="Unsaved changes" title="Unsaved changes">●</span> : null}
        {isReadonly ? <span class="ed-badge-ro">Read only</span> : null}
        <span class="ed-grow" />
        <button type="button" class="ed-btn" aria-pressed={wraps} onClick={() => chooses(!wraps)}>Wrap</button>
        <button type="button" class="ed-btn" onClick={() => setFinds(finds ?? "")}>Find</button>
        {mayEver(core, "doc.save") && !row.readonly ? <button type="button" class="ed-btn primary" disabled={!unsaved || !maySave} onClick={() => file.save()}>Save</button> : null}
      </div>
      {row.disk === "same" ? null : <OtherOnDisk key={row.disk} core={core} file={file} row={row} isLive={isLive} />}
      {finds === null ? null : <Find text={finds} found={found.length} looksFor={setFinds} goes={goes} closes={closes} />}
      <Field file={file} isReadonly={isReadonly} wraps={wraps} label={row.path} field={field} />
      <Status file={file} row={row} />
    </div>
  );
}
function Status({ file, row }: { file: Document; row: DocRow }) {
  const text = useStore(file.state, (it) => it.layers!.text), { to } = useStore(file.state, (it) => it.selection), isPlain = useStore(file.state, (it) => it.isPlain);
  const before = text.slice(0, to).split(/[\n\r\udc0d]/u);
  const says = [`Ln ${before.length}, Col ${[...before[before.length - 1]].length + 1}`, row.line_end === "crlf" ? "CRLF" : "LF", row.language, "UTF-8", isPlain && text ? "Colours off" : undefined];
  return <div class="ed-editor-status">{says.filter(Boolean).join(" · ")}</div>;
}

/** Whether this browser may do that, once its link is back. Typing goes on meanwhile. */
function mayEver(core: Core, command: "doc.edit" | "doc.save"): boolean {
  const { welcome, views } = core.shown.getState();
  return (welcome?.commands.includes(command) ?? false) && (views.actions?.can.includes(command) ?? true);
}
/** The key that is pressed with ⌘, or Ctrl where there is none. A capital one: with Shift. */
function chord(event: KeyboardEvent): string {
  const isApple = /Mac|iPhone|iPad/.test(navigator.platform);
  if (!(isApple ? event.metaKey : event.ctrlKey) || event.altKey || event.key.length !== 1) return "";
  return event.shiftKey ? event.key.toUpperCase() : event.key.toLowerCase();
}
