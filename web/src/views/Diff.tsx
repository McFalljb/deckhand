// A unified diff: each file's lines with both line numbers, long unchanged runs folded.

import { useMemo, useRef, useState } from "preact/hooks";
import type { ComponentChildren } from "preact";
import type { DiffLine } from "../net/doc.ts";
import { cx, Empty } from "../ui/kit.tsx";

export type DiffSide = "old" | "new";
export interface DiffRow extends DiffLine {
  hunk?: string;
}
export interface DiffFile {
  path: string;
  lines: DiffRow[];
}
export interface LinePick {
  readonly path: string;
  readonly side: DiffSide;
  readonly line: number;
  readonly hunk?: string;
  readonly text: string;
}

const META = /^(---|index|new file|deleted file|old mode|new mode|similarity index|rename (from|to)|Binary files) ?/;

// git's unified text as files and lines. Inside a hunk its header says how many lines follow, so a
// removed "-- x" or an added "++ x" is a line and not a file header.
export function parseUnified(text: string): DiffFile[] {
  const files: DiffFile[] = [];
  let cur: DiffFile | null = null;
  let a = 0, b = 0, oldLeft = 0, newLeft = 0, hunk = "";
  const file = (path: string) => files.push((cur = { path, lines: [] }));
  for (const line of text.replace(/\r\n?/g, "\n").split("\n")) {
    if (cur && (oldLeft > 0 || newLeft > 0)) {
      const c: DiffFile = cur;
      const op = line[0] ?? " ";
      if (op === "\\") continue; // "\ No newline at end of file"
      if (op === "+") c.lines.push({ op, text: line.slice(1), a: 0, b: b++, ...(hunk ? { hunk } : {}) }), newLeft--;
      else if (op === "-") c.lines.push({ op, text: line.slice(1), a: a++, b: 0, ...(hunk ? { hunk } : {}) }), oldLeft--;
      else c.lines.push({ op: " ", text: line.slice(1), a: a++, b: b++, ...(hunk ? { hunk } : {}) }), oldLeft--, newLeft--;
      continue;
    }
    const h = /^@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@/.exec(line);
    if (h) {
      if (!cur) file("");
      a = Number(h[1]);
      oldLeft = h[2] === undefined ? 1 : Number(h[2]);
      b = Number(h[3]);
      newLeft = h[4] === undefined ? 1 : Number(h[4]);
      hunk = line;
    } else if (line.startsWith("diff --git ")) file(line.replace(/^diff --git a\/.* b\//, ""));
    else if (line.startsWith("+++ ")) {
      const p = line.slice(4).replace(/^b\//, "");
      if (!cur) file(p);
      else if (p !== "/dev/null") (cur as DiffFile).path = p;
    } else if (META.test(line)) continue;
  }
  return files.filter((f) => f.lines.length || f.path);
}

/** First changed line in the new file for the first hunk of a unified diff (or its start line if positive). */
export function firstHunkLine(text: string): number | undefined {
  let oldStart = 0, newStart = 0, inHunk = false, a = 0, b = 0, oldLeft = 0, newLeft = 0;
  for (const line of text.replace(/\r\n?/g, "\n").split("\n")) {
    if (inHunk && (oldLeft > 0 || newLeft > 0)) {
      const op = line[0] ?? " ";
      if (op === "\\") continue;
      if (op === "+") return Math.max(1, b);
      if (op === "-") return Math.max(1, newStart + Math.max(0, a - oldStart));
      a++;
      b++;
      oldLeft--;
      newLeft--;
      continue;
    }
    if (inHunk) return newStart >= 1 ? newStart : undefined;
    const h = /^@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@/.exec(line);
    if (!h) continue;
    oldStart = a = Number(h[1]);
    oldLeft = h[2] === undefined ? 1 : Number(h[2]);
    newStart = b = Number(h[3]);
    newLeft = h[4] === undefined ? 1 : Number(h[4]);
    inHunk = true;
  }
  return inHunk && newStart >= 1 ? newStart : undefined;
}

const CONTEXT = 3; // unchanged lines kept around a change
const TINT = { "+": "bg-success-subtle", "-": "bg-danger-subtle", " ": "" };

function DiffFileView({ rev, f, onLine, picked, hunkAction }: { rev: number; f: DiffFile; onLine?: (pick: LinePick) => void; picked?: { readonly side: DiffSide; readonly line: number } | null; hunkAction?: (hunk: string, rev: number) => ComponentChildren }) {
  const [open, setOpen] = useState<ReadonlySet<number>>(new Set());
  const near = useMemo(() => {
    const keep = new Uint8Array(f.lines.length);
    f.lines.forEach((l, i) => l.op !== " " && keep.fill(1, Math.max(0, i - CONTEXT), i + CONTEXT + 1));
    return keep;
  }, [f]);
  const rows: ComponentChildren[] = [];
  let lastHunk = "";
  for (let i = 0; i < f.lines.length; i++) {
    if (!near[i] && !open.has(i)) {
      const from = i;
      while (i + 1 < f.lines.length && !near[i + 1]) i++;
      rows.push(
        <button key={`fold:${rev}:${from}`} type="button" class="block min-h-11 w-full min-w-11 cursor-pointer bg-subtle px-3 text-left text-muted hover:bg-hover fine:min-h-6" onClick={() => setOpen(new Set([...open, ...Array.from({ length: i - from + 1 }, (_, k) => from + k)]))}>
          Show {i - from + 1} unchanged lines
        </button>,
      );
      continue;
    }
    const l = f.lines[i];
    if (hunkAction && l.hunk && l.hunk !== lastHunk) {
      lastHunk = l.hunk;
      rows.push(
        <div key={`hunk:${rev}:${i}:${l.hunk}`} class="flex items-center justify-between gap-2 border-y border-subtle bg-subtle px-2 py-0.5 text-xs text-muted">
          <span class="truncate">{l.hunk}</span>
          {hunkAction(l.hunk, rev)}
        </div>,
      );
    }
    const side: DiffSide = l.op === "-" ? "old" : "new", lineNo = side === "old" ? l.a : l.b || l.a;
    const isPicked = picked?.side === side && picked?.line === lineNo;
    if (onLine && lineNo > 0) {
      const lineKey = `line:${rev}:${i}:${side}:${lineNo}:${l.op}:${l.text}`;
      rows.push(
        <div key={lineKey} class={cx("diff-line flex items-stretch", isPicked ? "bg-selected" : TINT[l.op])} data-op={l.op}>
          <button
            key={`btn:${lineKey}`}
            type="button"
            aria-label={`Comment on ${side} line ${lineNo}`}
            aria-pressed={isPicked}
            class="flex min-h-11 w-full min-w-11 cursor-pointer items-center text-left hover:bg-hover fine:min-h-6"
            onClick={() => onLine({ path: f.path, side, line: lineNo, hunk: l.hunk, text: l.text })}
          >
            <span class="w-[5ch] shrink-0 select-none pr-1 text-right text-muted" aria-hidden="true">{l.a || ""}</span>
            <span class="w-[5ch] shrink-0 select-none pr-1 text-right text-muted" aria-hidden="true">{l.b || ""}</span>
            <span class="min-w-0 flex-1 whitespace-pre-wrap break-words">{l.op}{l.text}</span>
          </button>
        </div>,
      );
      continue;
    }
    rows.push(
      <div key={`static:${rev}:${i}`} class={cx("diff-line flex", TINT[l.op])} data-op={l.op}>
        <span class="w-[5ch] shrink-0 select-none pr-1 text-right text-muted" aria-hidden="true">{l.a || ""}</span>
        <span class="w-[5ch] shrink-0 select-none pr-1 text-right text-muted" aria-hidden="true">{l.b || ""}</span>
        <span class="min-w-0 flex-1 whitespace-pre-wrap break-words">{l.op}{l.text}</span>
      </div>,
    );
  }
  return (
    <section aria-label={f.path || "Changes"} class="overflow-hidden rounded-md border border-default">
      {f.path ? <h3 class="break-all border-b border-default bg-panel px-3 py-1.5 font-semibold">{f.path}</h3> : null}
      <div>{rows}</div>
    </section>
  );
}

export function DiffView(props: { text?: string; files?: DiffFile[]; revision?: string; onLine?: (pick: LinePick) => void; picked?: { readonly side: DiffSide; readonly line: number } | null; hunkAction?: (hunk: string, rev: number) => ComponentChildren }) {
  const files = useMemo(() => props.files ?? parseUnified(props.text ?? ""), [props.text, props.files]);
  const revRef = useRef<{ readonly key: string | undefined; readonly files: DiffFile[] | undefined; readonly rev: number }>({ key: undefined, files: undefined, rev: 0 });
  const sourceKey = props.revision ?? props.text;
  if (revRef.current.key !== sourceKey || (sourceKey === undefined && revRef.current.files !== props.files)) {
    revRef.current = { key: sourceKey, files: props.files, rev: revRef.current.rev + 1 };
  }
  const rev = revRef.current.rev;
  if (!files.length) return <Empty>No changes.</Empty>;
  return <div class="flex flex-col gap-3 font-mono text-code">{files.map((f, i) => <DiffFileView key={`${rev}:${f.path}:${i}`} rev={rev} f={f} onLine={props.onLine} picked={props.picked} hunkAction={props.hunkAction} />)}</div>;
}
