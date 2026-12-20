// What a surface node shows in a browser (§3.2 ui.surface, DR-14): a terminal is the page's own
// xterm.js pane (app/Term.tsx: touch scroll, pinch zoom, raw keys, its stream), an editor the web
// editor over the core's document (WebEditor.tsx), a diff a unified diff with file jumps and a note
// back to the agent, Markdown a safe preview with its source. A browser, app or image surface lives
// only in the native window: a card says so and names the machine. A mirror (a view another pane
// holds) is never a second interactive copy: a terminal's is a read-only live preview (Term.tsx
// TermMirror: no keys, no focus, never term.resize), any other kind's a placeholder.

import { useEffect, useMemo, useReducer, useRef, useState } from "preact/hooks";
import type { ComponentChildren } from "preact";
import { hasFlag, viewNumber, VIEW_KIND, type UiNode } from "./types.ts";
import { parseMarkdown, type Block, type Inline } from "./markdown.ts";
import { DocClient, lineDiff, type DiffLine, type DocLink } from "./doc.ts";
import { WebEditor } from "./WebEditor.tsx";
import { PhoneTerm, TermMirror, TermPane } from "../app/Term.tsx";

// ---- Markdown ----

function inlines(xs: Inline[]): ComponentChildren {
  return xs.map((x, i) => {
    switch (x.t) {
      case "text": return x.s;
      case "code": return <code key={i}>{x.s}</code>;
      case "strong": return <strong key={i}>{inlines(x.c)}</strong>;
      case "em": return <em key={i}>{inlines(x.c)}</em>;
      case "link": return <a key={i} href={x.href} target="_blank" rel="noopener noreferrer">{inlines(x.c)}</a>;
    }
  });
}

function blocks(bs: Block[]): ComponentChildren {
  return bs.map((b, i) => {
    switch (b.t) {
      case "h": {
        const H = `h${Math.min(6, b.level + 1)}` as "h2";
        return <H key={i}>{inlines(b.c)}</H>;
      }
      case "p": return <p key={i}>{inlines(b.c)}</p>;
      case "ul": return <ul key={i}>{b.items.map((it, j) => <li key={j}>{inlines(it)}</li>)}</ul>;
      case "ol": return <ol key={i}>{b.items.map((it, j) => <li key={j}>{inlines(it)}</li>)}</ol>;
      case "pre": return <pre key={i} class="uit-md-code" data-lang={b.lang || undefined}><code>{b.s}</code></pre>;
      case "quote": return <blockquote key={i}>{blocks(b.c)}</blockquote>;
      case "hr": return <hr key={i} />;
    }
  });
}

// Preview (no HTML passes through: markdown.ts) or the source, the page's choice.
export function MarkdownView(props: { src: string; previewOnly?: boolean }) {
  const [source, setSource] = useState(false);
  const parsed = useMemo(() => parseMarkdown(props.src), [props.src]);
  return (
    <div class="uit-md">
      {!props.previewOnly && <div class="uit-md-bar" role="group" aria-label="Markdown view">
        <button type="button" class={"uit-chip" + (!source ? " on" : "")} aria-pressed={!source} onClick={() => setSource(false)}>Preview</button>
        <button type="button" class={"uit-chip" + (source ? " on" : "")} aria-pressed={source} onClick={() => setSource(true)}>Source</button>
      </div>}
      {source && !props.previewOnly ? <pre class="uit-md-source">{props.src}</pre> : <div class="uit-md-body">{blocks(parsed)}</div>}
    </div>
  );
}

// ---- unified diff ----

export interface DiffFile {
  path: string;
  lines: DiffLine[];
}

export function parseUnified(text: string): DiffFile[] {
  const files: DiffFile[] = [];
  let cur: DiffFile | null = null;
  let a = 0, b = 0;
  const file = (path: string) => {
    cur = { path, lines: [] };
    files.push(cur);
  };
  for (const line of text.replace(/\r\n?/g, "\n").split("\n")) {
    if (line.startsWith("diff --git ")) {
      file(line.replace(/^diff --git a\/\S+ b\//, ""));
      continue;
    }
    if (line.startsWith("+++ ")) {
      const p = line.slice(4).replace(/^b\//, "");
      if (cur && (cur as DiffFile).lines.length === 0) (cur as DiffFile).path = p === "/dev/null" ? (cur as DiffFile).path : p;
      else file(p);
      continue;
    }
    if (line.startsWith("--- ") || line.startsWith("index ") || line.startsWith("new file") || line.startsWith("deleted file")) continue;
    const h = /^@@ -(\d+)(?:,\d+)? \+(\d+)(?:,\d+)? @@/.exec(line);
    if (h) {
      if (!cur) file("");
      a = Number(h[1]);
      b = Number(h[2]);
      continue;
    }
    if (!cur) file("");
    const c = cur as unknown as DiffFile;
    if (line.startsWith("+")) c.lines.push({ op: "+", text: line.slice(1), a: 0, b: b++ });
    else if (line.startsWith("-")) c.lines.push({ op: "-", text: line.slice(1), a: a++, b: 0 });
    else if (line.startsWith(" ") || (line === "" && c.lines.length)) c.lines.push({ op: " ", text: line.slice(1), a: a++, b: b++ });
  }
  return files.filter((f) => f.lines.length || f.path);
}

export interface DiffNote {
  file: string;
  line: number;
  side: "old" | "new";
  text: string;
}

const CONTEXT = 3; // context lines kept around a change; longer runs fold (the page unfolds them)

function DiffFileView(props: { f: DiffFile; idx: number; onNote?: (n: DiffNote) => void }) {
  const { f } = props;
  const [open, setOpen] = useState<Set<number>>(new Set());
  const [noteAt, setNoteAt] = useState(-1);
  const [draft, setDraft] = useState("");
  // runs of context lines longer than 2 * CONTEXT fold to a button
  const rows: ComponentChildren[] = [];
  const near = f.lines.map((l, i) => l.op !== " " || f.lines.slice(Math.max(0, i - CONTEXT), i + CONTEXT + 1).some((x) => x.op !== " "));
  for (let i = 0; i < f.lines.length; i++) {
    if (!near[i] && !open.has(i)) {
      let j = i;
      while (j < f.lines.length && !near[j]) j++;
      const from = i;
      rows.push(
        <button key={"fold" + i} type="button" class="uit-diff-fold" onClick={() => setOpen(new Set([...open, ...Array.from({ length: j - from }, (_, k) => from + k)]))}>
          Show {j - from} unchanged lines
        </button>,
      );
      i = j - 1;
      continue;
    }
    const l = f.lines[i];
    const line = l.b || l.a;
    rows.push(
      <div key={i} class={"uit-diff-line" + (l.op === "+" ? " add" : l.op === "-" ? " del" : "") + (noteAt === i ? " noted" : "")}>
        <span class="uit-diff-no" aria-hidden="true">{l.a || ""}</span>
        <span class="uit-diff-no" aria-hidden="true">{l.b || ""}</span>
        <span class="uit-diff-text">{l.op}{l.text}</span>
        {props.onNote ? (
          <button type="button" class="uit-diff-note-btn" aria-label={`Note on line ${line}`} onClick={() => (setNoteAt(i), setDraft(""))}>+</button>
        ) : null}
      </div>,
    );
    if (noteAt === i && props.onNote) {
      rows.push(
        <div key={"note" + i} class="uit-diff-note" role="group" aria-label={`Note on ${f.path || "the change"} line ${line}`}>
          <textarea class="uit-diff-draft" rows={2} aria-label="Note to the agent" placeholder="A note for the agent about this line…" value={draft} onInput={(e) => setDraft((e.currentTarget as HTMLTextAreaElement).value)} />
          <div class="uit-row-end">
            <button type="button" class="uit-btn" onClick={() => setNoteAt(-1)}>Cancel</button>
            <button
              type="button"
              class="uit-btn primary"
              disabled={!draft.trim()}
              onClick={() => {
                props.onNote!({ file: f.path, line, side: l.b ? "new" : "old", text: draft.trim() });
                setNoteAt(-1);
                setDraft("");
              }}
            >
              Send note
            </button>
          </div>
        </div>,
      );
    }
  }
  return (
    <section class="uit-diff-file" id={`uit-diff-f${props.idx}`} aria-label={f.path || "Changes"}>
      {f.path ? <h3 class="uit-diff-path">{f.path}</h3> : null}
      <div class="uit-diff-body">{rows}</div>
    </section>
  );
}

export function DiffView(props: { text?: string; files?: DiffFile[]; onNote?: (n: DiffNote) => void }) {
  const files = useMemo(() => props.files ?? parseUnified(props.text ?? ""), [props.text, props.files]);
  if (!files.length) return <p class="uit-empty">No changes.</p>;
  return (
    <div class="uit-diff">
      {files.length > 1 ? (
        <nav class="uit-diff-jump" aria-label="Files in this change">
          {files.map((f, i) => (
            <a key={i} href={`#uit-diff-f${i}`} class="uit-chip" onClick={(e) => {
              const el = (e.currentTarget as HTMLElement).ownerDocument.getElementById?.(`uit-diff-f${i}`);
              if (el) {
                e.preventDefault();
                el.scrollIntoView({ block: "start" });
              }
            }}>{f.path || `File ${i + 1}`}</a>
          ))}
        </nav>
      ) : null}
      {files.map((f, i) => <DiffFileView key={f.path + i} f={f} idx={i} onNote={props.onNote} />)}
    </div>
  );
}

// ---- platform-only ----

export function PlatformCard(props: { kind: string; host: string }) {
  const what = props.kind === "app" ? "app" : props.kind === "image" ? "image" : "browser";
  return (
    <div class="uit-platform" role="note">
      <strong>Native {what} surface — open on {props.host}</strong>
      <span class="uit-muted">This {what} runs in the Deckhand window on {props.host}. It is not shown in a web browser.</span>
    </div>
  );
}

// ---- surfaces ----

export interface SurfaceDeps {
  link: DocLink & { store?: { sections: Map<string, any>; subscribe(fn: () => void): () => void } };
  host: string;
  phone: boolean;
  dispatch(node: string, event: "submit", args: Record<string, unknown>): boolean;
}

function target(n: UiNode): { tabId?: number; docId?: number } {
  const v = viewNumber(n.surface.view);
  return n.surface.vk === VIEW_KIND.doc ? { docId: v } : { tabId: v };
}

// A read-only document's text (markdown and diff surfaces).
function useDocText(deps: SurfaceDeps, n: UiNode): DocClient {
  const client = useMemo(() => new DocClient(deps.link, target(n)), [n.surface.view, n.surface.vk]);
  const [, tick] = useReducer((x: number) => x + 1, 0);
  const bump = () => tick(0);
  useEffect(() => {
    const off = client.subscribe(bump);
    void client.open();
    return () => (off(), client.dispose());
  }, [client]);
  return client;
}

function MarkdownSurface(props: { deps: SurfaceDeps; node: UiNode }) {
  const c = useDocText(props.deps, props.node);
  if (c.loading) return <p class="uit-empty">{c.error || "Opening…"}</p>;
  return <MarkdownView src={c.local} previewOnly={props.node.surface.vk === VIEW_KIND.tab} />;
}

function DiffSurface(props: { deps: SurfaceDeps; node: UiNode }) {
  const c = useDocText(props.deps, props.node);
  const [lines, setLines] = useState<DiffLine[] | null>(null);
  useEffect(() => {
    if (c.loading) return;
    void props.deps.link.run({ type: "doc_compare", doc_id: c.docId, against: "head" }).then((r) => {
      setLines(r.ok && typeof r.data?.text === "string" ? lineDiff(r.data.text, c.local) : []);
    });
  }, [c.loading, c.rev]);
  if (c.loading || !lines) return <p class="uit-empty">{c.error || "Opening…"}</p>;
  const path = String(props.node.sem.label || props.node.key || "");
  return <DiffView files={[{ path, lines }]} onNote={props.node.events[2] ? (note) => props.deps.dispatch(props.node.id, "submit", { ...note }) : undefined} />;
}

// A Mac-sized grid can outlive an orientation change or belong to another
// device. Pan only the horizontal viewport; xterm still owns rows and scrollback.
export function revealTermCursor(viewport: HTMLElement) {
  const cursor = viewport.querySelector(".xterm-cursor");
  if (!cursor) return;
  const box = viewport.getBoundingClientRect(), cell = cursor.getBoundingClientRect();
  if (cell.left < box.left) viewport.scrollLeft -= box.left - cell.left;
  else if (cell.right > box.right) viewport.scrollLeft += cell.right - box.right;
}

// The terminal that has the keyboard: the one last pointed at or focused (else a selected one).
let activeTerm = 0;
const termListeners = new Set<() => void>();
function TermSurface(props: { node: UiNode; deps: SurfaceDeps }) {
  const tabId = viewNumber(props.node.surface.view);
  const [, tick] = useReducer((x: number) => x + 1, 0);
  const bump = () => tick(0);
  useEffect(() => {
    termListeners.add(bump);
    return () => {
      termListeners.delete(bump);
      if (activeTerm === tabId) activeTerm = 0;
    };
  }, [tabId]);
  // The compact shell reuses its one surface when Tabs switches its view.
  // Follow that view before the old listener cleans up, not after another tap.
  const previousTab = useRef(tabId);
  if (props.deps.phone && activeTerm === previousTab.current) activeTerm = tabId;
  previousTab.current = tabId;
  if (!activeTerm && (hasFlag(props.node, "selected") || !termListeners.size)) activeTerm = tabId;
  const take = () => {
    if (activeTerm === tabId) return;
    activeTerm = tabId;
    for (const fn of termListeners) fn();
  };
  const pane = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (typeof MutationObserver === "undefined") return;
    const viewport = pane.current?.querySelector<HTMLElement>(".term");
    const screen = viewport?.querySelector<HTMLElement>(".xterm-screen");
    if (!viewport || !screen) return;
    const cursor = new MutationObserver(() => revealTermCursor(viewport));
    const size = new ResizeObserver(() => {
      cursor.disconnect();
      const wide = screen.offsetWidth > viewport.clientWidth;
      viewport.classList.toggle("uit-term-wide", wide);
      if (wide) {
        revealTermCursor(viewport);
        cursor.observe(screen, { childList: true, subtree: true });
      } else viewport.scrollLeft = 0;
    });
    size.observe(screen);
    size.observe(viewport);
    return () => { size.disconnect(); cursor.disconnect(); };
  }, [tabId, props.deps.phone]);
  // a phone's: the key bar under it (raw keys always in reach)
  return (
    <div class="uit-term" ref={pane} onPointerDown={take} onFocusIn={take}>
      {props.deps.phone ? (
        <PhoneTerm tabId={tabId} attachable={tabId > 0} focused={activeTerm === tabId} />
      ) : (
        <TermPane tabId={tabId} attachable={tabId > 0} focused={activeTerm === tabId} keyboard />
      )}
    </div>
  );
}

export function SurfaceView(props: { node: UiNode; deps: SurfaceDeps }) {
  const { node, deps } = props;
  if (hasFlag(node, "mirror")) {
    if (node.surface.kind === "terminal") {
      return (
        <div class="uit-term uit-term-mirror">
          <TermMirror tabId={viewNumber(node.surface.view)} />
        </div>
      );
    }
    return (
      <div class="uit-mirror" role="note">
        Shown in another pane
      </div>
    );
  }
  switch (node.surface.kind) {
    case "terminal":
      return <TermSurface node={node} deps={deps} />;
    case "editor":
      return <WebEditor link={deps.link} target={target(node)} title={node.sem.label || node.key} tabTitle={!!node.sem.label && node.surface.vk === VIEW_KIND.tab} />;
    case "markdown":
      return <MarkdownSurface deps={deps} node={node} />;
    case "diff":
      return <DiffSurface deps={deps} node={node} />;
    default:
      return <PlatformCard kind={node.surface.kind} host={deps.host} />;
  }
}
