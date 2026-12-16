// The web code editor (DR-11/DR-14): a text area over the core's document (doc.ts DocClient), so
// it works with the Mac's window closed and against a Linux-only core. Typing, the caret,
// selection, scroll and IME composition are the page's; committed text goes as doc_edit batches.
// Line numbers, find (⌘F / Ctrl+F), save (⌘S / Ctrl+S), undo and redo through the core, a dirty
// mark, and when the file changed on disk under unsaved edits a banner: Compare, Reload, Keep mine,
// Overwrite.

import { useEffect, useLayoutEffect, useMemo, useReducer, useRef, useState } from "preact/hooks";
import { DocClient, docRows, type DiffLine, type DocLink, type DocTarget } from "./doc.ts";
import { DiffView } from "./Surfaces.tsx";

export type EditorLink = DocLink;

// doc.syntax ordinals (src/syntax/syntax.odin). The generated CSS variables
// are checked against the light and dark Lua palettes by tools/theme.mjs.
const TOKEN = ["plain", "comment", "keyword", "string", "escape", "number", "constant", "function", "type", "property", "attribute", "tag", "operator", "punctuation", "heading", "link"];

function paint(text: string, start: number, tokens: Uint8Array) {
  const parts = [];
  for (let i = 0; i < text.length;) {
    const kind = tokens[start + i];
    let end = i + 1;
    while (end < text.length && tokens[start + end] === kind) end++;
    const value = text.slice(i, end);
    const name = `syn-${TOKEN[kind]}`;
    parts.push(kind ? <span class={name} style={{ color: `var(--${name})` }}>{value}</span> : value);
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

// The text area holds client.view (every line end "\n", as a <textarea> reads and writes it); its
// edits go back through editView, which keeps the file's own line ends ("\r\n" stays "\r\n").
export function WebEditor(props: { link: EditorLink; target: DocTarget; title?: string; tabTitle?: boolean; onClient?: (c: DocClient) => void }) {
  const client = useMemo(() => new DocClient(props.link, props.target, { interactive: true }), [props.target.tabId, props.target.docId, props.target.path]);
  const [, tick] = useReducer((x: number) => x + 1, 0);
  const bump = () => tick(0);
  const area = useRef<HTMLTextAreaElement>(null);
  const gutter = useRef<HTMLDivElement>(null);
  const mirror = useRef<HTMLDivElement>(null);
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
        el.focus();
        el.setSelectionRange(pos, pos);
        client.select([pos, pos]);
        bump();
        const row = mirror.current?.children?.[line - 1] as HTMLElement | undefined;
        el.scrollTop = Math.max(0, (row?.offsetTop ?? (line - 1) * 20) - el.clientHeight / 2);
      } else return false;
      return true;
    });
    return () => { editors.delete(key); };
  }, [client, narrow]);
  const [compare, setCompare] = useState<DiffLine[] | null>(null);

  useEffect(() => {
    props.onClient?.(client);
    const off = client.subscribe(bump);
    void client.open();
    const store = props.link.store;
    const row = () => client.setRow(docRows(store?.sections.get("docs")).find((r) => r.id === client.docId));
    const offStore = store?.subscribe(row);
    return () => {
      off();
      offStore?.();
      client.dispose();
    };
  }, [client]);

  // the core's text into the area when it differs (a snap, another client's batch): the caret
  // where the client mapped it, the scroll kept; never while an IME composes
  useLayoutEffect(() => {
    const el = area.current;
    const view = client.view;
    if (!el || client.loading || client.composing || el.value === view) return;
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
  }, [client, client.loading]);

  const view = client.view;
  const lines = useMemo(() => view.split("\n"), [view]);
  const syntax = client.syntax;
  const tokens = syntax?.length && syntax.length === view.length ? syntax : undefined;
  // Plain off-screen lines preserve scroll geometry without a DOM node per token.
  const [range, setRange] = useState([0, 128]);
  const painted = useMemo(() => {
    if (!wrap && !tokens) return null;
    let start = 0;
    return lines.map((text, i) => {
      const visible = lines.length <= 128 || (i >= range[0] && i < range[1]);
      const content = tokens && text && visible ? paint(text, start, tokens) : text || " ";
      start += text.length + 1;
      return <div key={i}>{wrap && <span class="uit-wrap-number">{i + 1}</span>}{content}</div>;
    });
  }, [lines, tokens, wrap, range]);
  const syncScroll = () => {
    const el = area.current;
    if (!el) return;
    if (gutter.current) gutter.current.scrollTop = el.scrollTop;
    if (mirror.current) {
      mirror.current.scrollTop = el.scrollTop;
      mirror.current.scrollLeft = el.scrollLeft;
      if (!tokens || lines.length <= 128) return;
      let first = Math.floor(el.scrollTop / 20);
      if (wrap) {
        // A logical line can occupy several visual lines. Find its real top.
        const rows = mirror.current.children;
        let lo = 0, hi = rows.length;
        while (lo + 1 < hi) {
          const mid = (lo + hi) >>> 1;
          if ((rows[mid] as HTMLElement).offsetTop <= el.scrollTop) lo = mid;
          else hi = mid;
        }
        first = lo;
      }
      const last = first + Math.ceil(el.clientHeight / 20);
      if ((first < range[0] + 16 && range[0] > 0) || last > range[1] - 16) setRange([Math.max(0, first - 64), last + 64]);
    }
  };
  useLayoutEffect(() => {
    syncScroll();
    if (!area.current || !tokens || lines.length <= 128) return;
    const observer = new ResizeObserver(syncScroll);
    observer.observe(area.current);
    return () => observer.disconnect();
  }, [painted]);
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
        if (!e.repeat) void props.link.run({ type: "set_focus", widget: "palette:goto_symbol" });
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
    <div class="uit-editor" ref={editor} onKeyDown={onKey}>
      <div class="uit-editor-bar" role="toolbar" aria-label={`Edit ${name}`}>
        {!props.tabTitle && <span class="uit-editor-name" title={name}>{name}</span>}
        {client.dirty ? <span class="uit-dirty" role="status" aria-label="Unsaved changes" title="Unsaved changes">●</span> : null}
        {client.readonly ? <span class="uit-badge-ro">Read only</span> : null}
        <span class="uit-grow" />
        <button type="button" class="uit-btn" aria-pressed={wrap} onClick={() => setWrap(!wrap)}>Wrap</button>
        <button type="button" class="uit-btn" aria-label="Find" onClick={() => (setFind(find ?? ""), queueMicrotask(() => findBox.current?.focus()))}>Find</button>
        <button type="button" class="uit-btn primary" disabled={!client.dirty || client.readonly} onClick={() => void client.save()}>Save</button>
      </div>
      {client.conflict ? (
        <div class="uit-conflict" role="alert">
          <span class="uit-grow">The file changed on disk while you have unsaved edits.</span>
          <button type="button" class="uit-btn" onClick={async () => setCompare(await client.compare())}>Compare</button>
          <button type="button" class="uit-btn" onClick={() => void client.reload()}>Reload</button>
          <button type="button" class="uit-btn" onClick={() => void client.keep()}>Keep mine</button>
          <button type="button" class="uit-btn danger" onClick={() => void client.overwrite()}>Overwrite</button>
        </div>
      ) : null}
      {client.reloadConfirm ? (
        <div class="uit-conflict uit-reload-confirm" role="alertdialog" aria-label="Confirm reload">
          <span class="uit-grow">{client.reloadConfirm.summary}</span>
          <button type="button" class="uit-btn danger" onClick={() => void client.reload(client.reloadConfirm?.token)}>Discard and reload</button>
          <button type="button" class="uit-btn" onClick={() => client.cancelReload()}>Cancel</button>
        </div>
      ) : null}
      {find !== null ? (
        <div class="uit-find" role="search">
          <input
            ref={findBox}
            class="uit-find-input"
            aria-label="Find in document"
            value={find}
            onInput={(e) => setFind((e.currentTarget as HTMLInputElement).value)}
            onKeyDown={(e: KeyboardEvent) => {
              if (e.key === "Enter") (e.preventDefault(), findNext(e.shiftKey));
              else if (e.key === "Escape") (e.preventDefault(), setFind(null), area.current?.focus());
            }}
          />
          <span class="uit-muted" aria-live="polite">{find ? `${matches} found` : ""}</span>
          <button type="button" class="uit-btn" onClick={() => findNext(true)}>Previous</button>
          <button type="button" class="uit-btn" onClick={() => findNext()}>Next</button>
          <button type="button" class="uit-btn" aria-label="Close find" onClick={() => setFind(null)}>×</button>
        </div>
      ) : null}
      {compare ? (
        <div class="uit-compare">
          <div class="uit-editor-bar">
            <span class="uit-grow">Disk (left) and your version</span>
            <button type="button" class="uit-btn" onClick={() => setCompare(null)}>Close compare</button>
          </div>
          <DiffView files={[{ path: name, lines: compare }]} />
        </div>
      ) : null}
      {client.error ? <div class="uit-editor-error" role="alert">{client.error}</div> : null}
      {client.loading ? (
        <p class="uit-empty">Opening…</p>
      ) : (
        <div class="uit-editor-body" style={{ "--digits": `${String(lines.length).length}ch` }}>
          {!wrap && <div class="uit-gutter" ref={gutter} aria-hidden="true">
            {lines.map((_, i) => <div key={i} class="uit-ln">{i + 1}</div>)}
          </div>}
          <div class="uit-code-stack">
            {/* Mirror at the textarea's exact width. Only the textarea edits,
                selects, handles IME and exposes its value to screen readers. */}
            {painted && <div class={`uit-code-mirror${wrap ? " uit-wrap-lines" : ""}${tokens ? " uit-painted" : ""}`} ref={mirror} aria-hidden="true">
              {painted}
            </div>}
            <textarea
              ref={area}
              class="uit-code"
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
              onScroll={syncScroll}
              onBlur={() => client.flushNow()}
            />
          </div>
        </div>
      )}
      {!client.loading && <div class="uit-editor-status">Ln {line}, Col {column} · {client.eol === "\r\n" ? "CRLF" : "LF"}{markdown && " · Markdown"} · UTF-8{syntax === null && view.length > 0 && " · Large file · colours off"}</div>}
    </div>
  );
}

export function countMatches(text: string, q: string): number {
  if (!q) return 0;
  let n = 0;
  for (let i = text.indexOf(q); i >= 0; i = text.indexOf(q, i + q.length)) n++;
  return n;
}
