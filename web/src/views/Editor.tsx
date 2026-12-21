// The code editor: a text area over the core's document (doc.ts DocClient), so
// it works with the Mac's window closed and against a Linux-only core. Typing, the caret,
// selection, scroll and IME composition are the page's; committed text goes as doc_edit batches.
// Line numbers, find (⌘F / Ctrl+F), save (⌘S / Ctrl+S), undo and redo through the core, a dirty
// mark, and when the file changed on disk under unsaved edits a banner: Compare, Reload, Keep mine,
// Overwrite.

import { useEffect, useLayoutEffect, useMemo, useReducer, useRef, useState } from "preact/hooks";
import { DocClient, docRows, type DiffLine, type DocLink, type DocTarget } from "../net/doc.ts";
import { DiffView } from "./Diff.tsx";

export type EditorLink = DocLink;

// doc.syntax ordinals (src/syntax/syntax.odin); editor.css inks them from the theme.
const TOKEN = ["plain", "comment", "keyword", "string", "escape", "number", "constant", "function", "type", "property", "attribute", "tag", "operator", "punctuation", "heading", "link"];

function paint(text: string, start: number, tokens: Uint8Array) {
  const parts = [];
  for (let i = 0; i < text.length;) {
    const kind = tokens[start + i];
    let end = i + 1;
    while (end < text.length && tokens[start + end] === kind) end++;
    const value = text.slice(i, end);
    parts.push(kind ? <span class={`syn-${TOKEN[kind]}`}>{value}</span> : value);
    i = end;
  }
  return parts;
}

// Like terminals, address the mounted view itself, not whichever element
// happened to hold DOM focus before the palette took the keyboard.
const editors = new Map<string, (id: string, line?: number) => boolean>();
export function editorPalette(id: string, tab: number, doc: number, line?: number): boolean {
  const run = editors.get(`tab:${tab}`) ?? editors.get(`doc:${doc}`);
  return run?.(id, line) ?? false;
}

// The ⌘ (Ctrl off a Mac) chord of a key event: "s", "f", "z", "Z" (shifted) or "".
function chord(e: KeyboardEvent): string {
  const mac = /Mac|iPhone|iPad/.test(typeof navigator === "undefined" ? "" : navigator.platform);
  if (!(mac ? e.metaKey : e.ctrlKey) || e.altKey) return "";
  const k = e.key.length === 1 ? e.key.toLowerCase() : e.key;
  return e.shiftKey ? k.toUpperCase() : k;
}

// An editor that went because the view did (the page shows who has it instead): its document, with
// what the core has not confirmed, for the editor drawn when the view is back.
const parked = new WeakMap<EditorLink, Map<string, DocClient>>();
function docFor(link: EditorLink, target: DocTarget, key: string): DocClient {
  const kept = parked.get(link)?.get(key);
  parked.get(link)?.delete(key);
  return kept ?? new DocClient(link, target, { interactive: true });
}
function park(link: EditorLink, key: string, client: DocClient): void {
  if (!parked.has(link)) parked.set(link, new Map());
  parked.get(link)!.set(key, client);
}

// live: the socket commands go on, 0 none (Doc.tsx useLive): the document is opened on each.
// The text area holds client.view (every line end "\n", as a <textarea> reads and writes it); its
// edits go back through editView, which keeps the file's own line ends ("\r\n" stays "\r\n").
export function Editor(props: { link: EditorLink; target: DocTarget; title?: string; tabTitle?: boolean; onClient?: (c: DocClient) => void; onSymbols?: () => void; live?: number }) {
  const { link, target, live = 1 } = props;
  const docKey = `${target.tabId ?? ""}:${target.docId ?? ""}:${target.path ?? ""}`;
  const client = useMemo(() => docFor(link, target, docKey), [link, docKey]);
  const can = (type: string) => link.can?.(type) !== false;
  const [, tick] = useReducer((x: number) => x + 1, 0);
  const bump = () => tick(0);
  const area = useRef<HTMLTextAreaElement>(null);
  const gutter = useRef<HTMLDivElement>(null);
  const mirror = useRef<HTMLDivElement>(null);
  const sheet = useRef<HTMLDivElement>(null);
  const syncScroll = useRef<() => void>(() => {});
  const findBox = useRef<HTMLInputElement>(null);
  const [find, setFind] = useState<string | null>(null);
  const editor = useRef<HTMLDivElement>(null);
  const [narrow, setNarrow] = useState(false);
  const [manualWrap, setWrap] = useState<boolean | null>(null);
  const wrap = manualWrap ?? narrow;
  useLayoutEffect(() => {
    const observer = new ResizeObserver(([entry]) => {
      // An 80-column line in the configured 13px mono face plus the gutter.
      setNarrow(entry.contentRect.width < 672);
    });
    observer.observe(editor.current!);
    return () => observer.disconnect();
  }, []);
  useEffect(() => {
    const key = props.target.tabId ? `tab:${props.target.tabId}` : `doc:${props.target.docId}`;
    let pendingFocus: MutationObserver | undefined;
    editors.set(key, (id, line) => {
      const el = area.current;
      if (!el) return false;
      if (id === "find_in_file") {
        setFind((old) => old ?? "");
        queueMicrotask(() => findBox.current?.focus());
      } else if (id === "toggle_wrap") {
        setWrap((old) => !(old ?? narrow));
      } else if ((id === "goto_line" || id === "goto_symbol") && line && Number.isSafeInteger(line) && line > 0) {
        let pos = 0;
        for (let i = 1; i < line; i++) {
          pos = el.value.indexOf("\n", pos) + 1;
          if (!pos) return false;
        }
        // DialogLayer restores its trigger synchronously when clearing inert.
        // Focus after that cleanup, not while the editor is still blocked.
        pendingFocus?.disconnect();
        const blocked = el.closest("[inert]");
        if (blocked) {
          pendingFocus = new MutationObserver(() => {
            pendingFocus?.disconnect();
            el.focus({ preventScroll: true });
          });
          pendingFocus.observe(blocked, { attributeFilter: ["inert"] });
        } else el.focus({ preventScroll: true });
        el.setSelectionRange(pos, pos);
        client.select([pos, pos]);
        bump();
        const row = wrap ? mirror.current?.children?.[line - 1] as HTMLElement | undefined : undefined;
        el.scrollTop = Math.max(0, (row?.offsetTop ?? (line - 1) * 20) - el.clientHeight / 2);
        el.scrollLeft = 0;
        syncScroll.current();
      } else return false;
      return true;
    });
    return () => { pendingFocus?.disconnect(); editors.delete(key); };
  }, [client, narrow, wrap]);
  const [compare, setCompare] = useState<DiffLine[] | null>(null);

  useEffect(() => {
    props.onClient?.(client);
    const off = client.subscribe(bump);
    const store = link.store;
    const row = () => client.setRow(docRows(store?.sections.get("docs")).find((r) => r.id === client.docId));
    const offStore = store?.subscribe(row);
    return () => {
      off();
      offStore?.();
      client.dispose();
      if (link.live?.() === false) park(link, docKey, client);
    };
  }, [client]);
  useEffect(() => {
    if (live) void client.open();
  }, [client, live]);
  const ready = !client.loading && client.docId !== 0; // there is a text to show

  // the core's text into the area when it differs (a snap, another client's batch): the caret
  // where the client mapped it, the scroll kept; never while an IME composes
  useLayoutEffect(() => {
    const el = area.current;
    const view = client.view;
    if (!el || !ready || client.composing || el.value === view) return;
    const top = el.scrollTop;
    el.value = view;
    const [a, b] = client.viewSelection;
    el.setSelectionRange(a, b);
    el.scrollTop = top;
  });

  useEffect(() => {
    const el = area.current;
    if (!el) return;
    const start = () => client.setComposing(true);
    const select = () => {
      client.select([el.selectionStart, el.selectionEnd]);
      bump();
    };
    // the commit is read while still composing (against the area's text, not a remote batch's)
    const end = () => {
      client.editView(el.value, [el.selectionStart, el.selectionEnd]);
      client.setComposing(false);
    };
    el.addEventListener("selectionchange", select);
    el.addEventListener("compositionstart", start);
    el.addEventListener("compositionend", end);
    return () => {
      el.removeEventListener("selectionchange", select);
      el.removeEventListener("compositionstart", start);
      el.removeEventListener("compositionend", end);
    };
  }, [client, ready]);

  const view = client.view;
  const lines = useMemo(() => view.split("\n"), [view]);
  const syntax = client.syntax;
  const tokens = syntax?.length && syntax.length === view.length ? syntax : undefined;
  // Non-wrapped rows are exactly 20px tall. Wrapped rows must stay mounted
  // to measure their real heights, but only the viewport needs token spans.
  const [range, setRange] = useState([0, 128]);
  const first = lines.length <= 128 ? 0 : Math.min(range[0], lines.length);
  const last = lines.length <= 128 ? lines.length : Math.min(range[1], lines.length);
  const padding = { paddingTop: first * 20, paddingBottom: (lines.length - last) * 20 };
  const painted = useMemo(() => {
    let start = 0;
    if (!wrap) for (let i = 0; i < first; i++) start += lines[i].length + 1;
    return (wrap ? lines : lines.slice(first, last)).map((text, index) => {
      const i = wrap ? index : first + index;
      const content = tokens && text && i >= first && i < last ? paint(text, start, tokens) : text || " ";
      start += text.length + 1;
      return <div key={i}>{wrap && <span class="ed-wrap-number">{i + 1}</span>}{content}</div>;
    });
  }, [lines, tokens, wrap, first, last]);
  const numbers = useMemo(() => Array.from({ length: last - first }, (_, i) =>
    <div key={first + i} class="ed-ln">{first + i + 1}</div>), [first, last]);
  // Palette callbacks and the long-lived ResizeObserver need the latest range.
  syncScroll.current = () => {
    const el = area.current;
    if (!el || !mirror.current) return;
    const top = el.scrollTop, left = el.scrollLeft, height = el.clientHeight;
    if (gutter.current && sheet.current) {
      // Match the textarea even when its longest line is outside the DOM,
      // and account for classic horizontal scrollbars below the last row.
      sheet.current.style.width = `${el.scrollWidth}px`;
      gutter.current.style.height = `${height}px`;
      gutter.current.scrollTop = top;
    }
    mirror.current.scrollTop = top;
    mirror.current.scrollLeft = left;
    if (lines.length <= 128) return;
    let row = Math.floor(top / 20);
    if (wrap) {
      // A logical line can occupy several visual lines. Find its real top.
      const rows = mirror.current.children;
      let lo = 0, hi = rows.length;
      while (lo + 1 < hi) {
        const mid = (lo + hi) >>> 1;
        if ((rows[mid] as HTMLElement).offsetTop <= top) lo = mid;
        else hi = mid;
      }
      row = lo;
    }
    const end = row + Math.ceil(height / 20);
    if ((row < range[0] + 16 && range[0] > 0) || end > range[1] - 16) setRange([Math.max(0, row - 64), end + 64]);
  };
  useLayoutEffect(() => syncScroll.current(), [ready, wrap, lines]);
  useLayoutEffect(() => {
    if (!area.current) return;
    const observer = new ResizeObserver(() => syncScroll.current());
    observer.observe(area.current);
    return () => observer.disconnect();
  }, [ready]);
  const caret = client.viewSelection[1];
  const line = view.slice(0, caret).split("\n").length;
  const column = Array.from(view.slice(view.lastIndexOf("\n", caret - 1) + 1, caret)).length + 1;
  const matches = find ? countMatches(view, find) : 0;

  const findNext = (back = false) => {
    const el = area.current;
    if (!el || !find) return;
    const text = client.view;
    const from = back ? el.selectionStart - 1 : el.selectionEnd;
    let at = back ? text.lastIndexOf(find, Math.max(0, from)) : text.indexOf(find, from);
    if (at < 0) at = back ? text.lastIndexOf(find) : text.indexOf(find);
    if (at < 0) return;
    el.setSelectionRange(at, at + find.length);
    client.select([at, at + find.length]);
    tick(0);
  };

  const onKey = (e: KeyboardEvent) => {
    if ((e as any).isComposing) return;
    switch (chord(e)) {
      case "O":
        e.preventDefault();
        if (!e.repeat) props.onSymbols?.();
        return;
      case "s":
        e.preventDefault();
        void client.save();
        return;
      case "f":
        e.preventDefault();
        setFind(find ?? "");
        queueMicrotask(() => findBox.current?.focus());
        return;
      case "z":
        e.preventDefault();
        void client.undo();
        return;
      case "Z":
      case "y":
        e.preventDefault();
        void client.redo();
        return;
    }
  };

  const name = props.title || props.target.path || (client.docId ? `Document ${client.docId}` : "Document");
  const markdown = /\.(md|markdown|mdx)$/i.test(name);
  return (
    <div class="ed-editor" ref={editor} onKeyDown={onKey}>
      <div class="ed-editor-bar" role="toolbar" aria-label={`Edit ${name}`}>
        {!props.tabTitle && <span class="ed-editor-name" title={name}>{name}</span>}
        {client.dirty ? <span class="ed-dirty" role="status" aria-label="Unsaved changes" title="Unsaved changes">●</span> : null}
        {client.readonly ? <span class="ed-badge-ro">Read only</span> : null}
        <span class="ed-grow" />
        <button type="button" class="ed-btn" aria-pressed={wrap} onClick={() => setWrap(!wrap)}>Wrap</button>
        <button type="button" class="ed-btn" aria-label="Find" onClick={() => (setFind(find ?? ""), queueMicrotask(() => findBox.current?.focus()))}>Find</button>
        <button type="button" class="ed-btn primary" disabled={!client.dirty || client.readonly || !can("doc_save")} onClick={() => void client.save()}>Save</button>
      </div>
      {client.conflict ? (
        <div class="ed-conflict" role="alert">
          <span class="ed-grow">The file changed on disk while you have unsaved edits.</span>
          {can("doc_compare") && <button type="button" class="ed-btn" onClick={async () => setCompare(await client.compare())}>Compare</button>}
          {can("doc_reload") && <button type="button" class="ed-btn" onClick={() => void client.reload()}>Reload</button>}
          {can("doc_keep") && <button type="button" class="ed-btn" onClick={() => void client.keep()}>Keep mine</button>}
          {can("doc_save") && <button type="button" class="ed-btn danger" onClick={() => void client.overwrite()}>Overwrite</button>}
        </div>
      ) : null}
      {client.reloadConfirm ? (
        <div class="ed-conflict ed-reload-confirm" role="alertdialog" aria-label="Confirm reload">
          <span class="ed-grow">{client.reloadConfirm.summary}</span>
          <button type="button" class="ed-btn danger" onClick={() => void client.reload(client.reloadConfirm?.token)}>Discard and reload</button>
          <button type="button" class="ed-btn" onClick={() => client.cancelReload()}>Cancel</button>
        </div>
      ) : null}
      {find !== null ? (
        <div class="ed-find" role="search">
          <input
            ref={findBox}
            class="ed-find-input"
            aria-label="Find in document"
            value={find}
            onInput={(e) => setFind((e.currentTarget as HTMLInputElement).value)}
            onKeyDown={(e: KeyboardEvent) => {
              if (e.key === "Enter") (e.preventDefault(), findNext(e.shiftKey));
              else if (e.key === "Escape") (e.preventDefault(), setFind(null), area.current?.focus());
            }}
          />
          <span class="ed-muted" aria-live="polite">{find ? `${matches} found` : ""}</span>
          <button type="button" class="ed-btn" onClick={() => findNext(true)}>Previous</button>
          <button type="button" class="ed-btn" onClick={() => findNext()}>Next</button>
          <button type="button" class="ed-btn" aria-label="Close find" onClick={() => setFind(null)}>×</button>
        </div>
      ) : null}
      {compare ? (
        <div class="ed-compare">
          <div class="ed-editor-bar">
            <span class="ed-grow">Disk (left) and your version</span>
            <button type="button" class="ed-btn" onClick={() => setCompare(null)}>Close compare</button>
          </div>
          <DiffView files={[{ path: name, lines: compare }]} />
        </div>
      ) : null}
      {client.error ? <div class="ed-editor-error" role="alert">{client.error}</div> : null}
      {client.loading ? (
        <p class="ed-empty">Opening…</p>
      ) : !ready ? null : (
        <div class="ed-editor-body" style={{ "--digits": `${String(lines.length).length}ch` }}>
          {!wrap && <div class="ed-gutter" ref={gutter} aria-hidden="true">
            <div style={padding}>{numbers}</div>
          </div>}
          <div class="ed-code-stack">
            {/* Mirror at the textarea's exact width. Only the textarea edits,
                selects, handles IME and exposes its value to screen readers. */}
            <div class={`ed-code-mirror${wrap ? " ed-wrap-lines" : ""}${tokens ? " ed-painted" : ""}`} ref={mirror} aria-hidden="true">
              {wrap ? painted : <div class="ed-code-sheet" ref={sheet}><div style={padding}>{painted}</div></div>}
            </div>
            <textarea
              ref={area}
              class="ed-code"
              spellcheck={false}
              aria-label={name}
              readOnly={client.readonly}
              wrap={wrap ? "soft" : "off"}
              style={{ whiteSpace: wrap ? "pre-wrap" : "pre" }}
              onInput={(e) => {
                const el = e.currentTarget as HTMLTextAreaElement;
                if (!client.editView(el.value, [el.selectionStart, el.selectionEnd])) el.value = client.view;
              }}
              onSelect={(e) => {
                const el = e.currentTarget as HTMLTextAreaElement;
                client.select([el.selectionStart, el.selectionEnd]);
                bump();
              }}
              onScroll={syncScroll.current}
              onBlur={() => client.flushNow()}
            />
          </div>
        </div>
      )}
      {ready && <div class="ed-editor-status">Ln {line}, Col {column} · {client.eol === "\r\n" ? "CRLF" : "LF"}{markdown && " · Markdown"} · UTF-8{client.syntaxOff && view.length > 0 && (client.syntaxOff === "large" ? " · Large file · colours off" : " · Colours off")}</div>}
    </div>
  );
}

export function countMatches(text: string, q: string): number {
  if (!q) return 0;
  let n = 0;
  for (let i = text.indexOf(q); i >= 0; i = text.indexOf(q, i + q.length)) n++;
  return n;
}
