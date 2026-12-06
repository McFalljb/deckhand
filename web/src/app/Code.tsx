// Code with syntax colours (highlight.ts) for the file tabs (CodeEdit) and Markdown's code blocks
// (CodeBlock). File text is untrusted: it goes into the page only as text nodes, never as markup.
//
// CodeEdit is a textarea (the browser's own editing, selection, undo, input methods and phone
// keyboards) over a layer that paints the same text in colour: the textarea's text is transparent,
// its caret and selection show, and the layer follows its scrolling. The layer holds only the lines
// in view and some either side (OVERSCAN), so a long file costs what a screenful does; a file over
// the limits (HL_MAX_BYTES, HL_MAX_LINES), of no known language, with line breaks other than \n and
// \r\n (paintable), or that the lexer fails on is the plain textarea as before.

import type { ComponentChildren } from "preact";
import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "preact/hooks";
import { highlightable, langForFence, langForPath, Lines, paintable, type Span } from "./highlight.ts";
import { codeMetrics } from "./phone.ts";
import { touchDistance } from "../termtouch.ts";
import { clampCodeFont, CODE_FONT_DEFAULT, codeLineHeight, pinchCodeFont } from "./reading.ts";

// The lexer's spans, or null (plain text) should it ever throw: a lexer bug never blanks the page.
function lexed(lexer: Lines, lines: string[], upTo: number): Span[][] | null {
  try {
    return lexer.get(lines, upTo);
  } catch (e) {
    console.error("highlight:", e);
    return null;
  }
}

const PAD_T = 8; // .code-text's top padding
const OVERSCAN = 60; // lines painted above and below the ones in view
const BLOCK_MAX_LINES = 2000; // a Markdown code block longer than this stays plain

// One line's text with its spans as coloured runs (text nodes and spans; never markup).
export function paint(line: string, spans: Span[] | undefined): ComponentChildren {
  if (!spans || !spans.length) return line;
  const out: ComponentChildren[] = [];
  let at = 0;
  for (const [a, b, t] of spans) {
    if (a > at) out.push(line.slice(at, a));
    out.push(<span class={"sy-" + t}>{line.slice(a, b)}</span>);
    at = b;
  }
  if (at < line.length) out.push(line.slice(at));
  return out;
}

// Text with line numbers: a gutter beside a textarea, scrolled together, coloured by path's language.
export function CodeEdit({ text, path, onEdit, phone = false }: { text: string; path: string; onEdit: (t: string) => void; phone?: boolean }) {
  const { cls, lineH: LINE_H } = codeMetrics(phone); // .code-edit's line-height
  const gutter = useRef<HTMLDivElement>(null);
  const area = useRef<HTMLTextAreaElement>(null);
  const layer = useRef<HTMLPreElement>(null);
  const lines = text.split("\n");
  const nums = useRef("");
  if (nums.current.split("\n").length !== lines.length) nums.current = Array.from({ length: lines.length }, (_, i) => i + 1).join("\n");
  const lang = langForPath(path);
  const on = lang !== "" && highlightable(text, lines.length) && paintable(text);
  const lexer = useRef<Lines | null>(null);
  if (on && lexer.current?.lang !== lang) lexer.current = new Lines(lang);
  // the lines painted: those in view (scroll top and height, from the textarea) and OVERSCAN either side
  const [view, setView] = useState({ top: 0, h: 1000 });
  const first = Math.max(0, Math.floor((view.top - PAD_T) / LINE_H) - OVERSCAN);
  const last = Math.min(lines.length - 1, Math.ceil((view.top + view.h) / LINE_H) + OVERSCAN);
  const spans = on ? lexed(lexer.current!, lines, last) : null;
  const follow = () => {
    const t = area.current;
    if (!t) return;
    if (gutter.current) gutter.current.scrollTop = t.scrollTop;
    if (layer.current) layer.current.style.transform = `translate(${-t.scrollLeft}px, ${-t.scrollTop}px)`;
    // past what is painted (less a margin): paint around the new view
    const top = Math.floor((t.scrollTop - PAD_T) / LINE_H);
    const bottom = Math.ceil((t.scrollTop + t.clientHeight) / LINE_H);
    if ((top < first + OVERSCAN / 3 && first > 0) || (bottom > last - OVERSCAN / 3 && last < lines.length - 1) || t.clientHeight !== view.h) {
      setView({ top: t.scrollTop, h: t.clientHeight });
    }
  };
  useLayoutEffect(follow);
  useLayoutEffect(() => {
    const t = area.current;
    // no autocorrect (iOS): as an attribute, since a browser with an autocorrect property reads
    // Preact's "off" as true
    t?.setAttribute("autocorrect", "off");
    if (!t || typeof ResizeObserver === "undefined") return;
    const ro = new ResizeObserver(() => setView({ top: t.scrollTop, h: t.clientHeight }));
    ro.observe(t);
    return () => ro.disconnect();
  }, []);
  return (
    <div class={cls}>
      <div class="code-gutter" ref={gutter} aria-hidden="true">{nums.current}</div>
      <div class="code-main">
        {spans ? (
          <div class="code-layer" aria-hidden="true">
            <pre class="code-paint" ref={layer}>
              <div style={{ height: first * LINE_H }} />
              {spans.slice(first).map((sp, k) => <div class="code-line">{paint(lines[first + k], sp)}</div>)}
            </pre>
          </div>
        ) : null}
        <textarea
          ref={area}
          class={"code-text" + (spans ? " painted" : "")}
          value={text}
          spellcheck={false}
          autocomplete="off"
          autocapitalize="off"
          wrap="off"
          onInput={(e) => onEdit((e.target as HTMLTextAreaElement).value)}
          onScroll={follow}
          onKeyDown={(e) => {
            if (e.key === "Tab" && !e.metaKey && !e.ctrlKey) {
              e.preventDefault();
              const t = e.target as HTMLTextAreaElement;
              t.setRangeText("\t", t.selectionStart, t.selectionEnd, "end");
              onEdit(t.value);
            }
          }}
        />
      </div>
    </div>
  );
}

// A Markdown code block, coloured by its fence's language ("" or unknown: plain).
export function CodeBlock({ text, lang }: { text: string; lang: string }) {
  const body = useMemo(() => {
    const l = langForFence(lang);
    const lines = text.split("\n");
    if (!l || lines.length > BLOCK_MAX_LINES || !highlightable(text, lines.length) || !paintable(text)) return text;
    const spans = lexed(new Lines(l), lines, lines.length - 1);
    if (!spans) return text;
    return lines.map((ln, k) => [paint(ln, spans[k]), k < lines.length - 1 ? "\n" : ""]);
  }, [text, lang]);
  return <pre class="md-code"><code>{body}</code></pre>;
}

const CODE_VIEW_CHUNK = 2000; // lines shown initially in read-only mode on phones

// Read-only syntax-highlighted code view for phones: selectable and scrollable without ever
// mounting a textarea or raising the soft keyboard. Supports line wrapping and two-finger pinch
// font resizing.
export function CodeView({
  text,
  path,
  wrap = true,
  fontSize = CODE_FONT_DEFAULT,
  onFontSize,
}: {
  text: string;
  path: string;
  wrap?: boolean;
  fontSize?: number;
  onFontSize?: (px: number) => void;
}) {
  const box = useRef<HTMLDivElement>(null);
  const [limit, setLimit] = useState(CODE_VIEW_CHUNK);
  useEffect(() => {
    setLimit(CODE_VIEW_CHUNK);
    if (box.current) {
      box.current.scrollTop = 0;
      box.current.scrollLeft = 0;
    }
  }, [path]);

  const size = clampCodeFont(fontSize);
  const lineH = codeLineHeight(size);
  const sizeRef = useRef(size);
  sizeRef.current = size;
  const onFontSizeRef = useRef(onFontSize);
  onFontSizeRef.current = onFontSize;

  useEffect(() => {
    const el = box.current;
    if (!el || !onFontSizeRef.current) return;
    let pinching = false;
    let startDist = 0;
    let startFont = sizeRef.current;
    let lastFont = startFont;

    const start = (e: TouchEvent) => {
      if (e.touches.length === 2 && onFontSizeRef.current) {
        pinching = true;
        startDist = touchDistance(e.touches[0], e.touches[1]);
        startFont = sizeRef.current;
        lastFont = startFont;
      } else {
        pinching = false;
      }
    };
    const move = (e: TouchEvent) => {
      if (!pinching || e.touches.length !== 2 || !onFontSizeRef.current) return;
      if (e.cancelable) e.preventDefault();
      const dist = touchDistance(e.touches[0], e.touches[1]);
      if (startDist < 10) {
        if (dist >= 10) {
          startDist = dist;
          startFont = sizeRef.current;
          lastFont = startFont;
        }
        return;
      }
      const next = pinchCodeFont(startFont, startDist, dist);
      if (next !== null && next !== lastFont) {
        lastFont = next;
        onFontSizeRef.current(next);
      }
    };
    const end = (e: TouchEvent) => {
      if (e.touches.length < 2) {
        pinching = false;
        startDist = 0;
      }
    };
    const gesture = (e: Event) => {
      if (onFontSizeRef.current && e.cancelable) e.preventDefault();
    };

    el.addEventListener("touchstart", start, { passive: true });
    el.addEventListener("touchmove", move, { passive: false });
    el.addEventListener("touchend", end, { passive: true });
    el.addEventListener("touchcancel", end, { passive: true });
    el.addEventListener("gesturestart", gesture, { passive: false });
    el.addEventListener("gesturechange", gesture, { passive: false });
    return () => {
      el.removeEventListener("touchstart", start);
      el.removeEventListener("touchmove", move);
      el.removeEventListener("touchend", end);
      el.removeEventListener("touchcancel", end);
      el.removeEventListener("gesturestart", gesture);
      el.removeEventListener("gesturechange", gesture);
    };
  }, [!!onFontSize]);

  const lines = useMemo(() => text.split("\n"), [text]);
  const visibleCount = Math.min(lines.length, limit);
  const lang = langForPath(path);
  const lexerRef = useRef<Lines | null>(null);
  const spans = useMemo(() => {
    if (!lang || !highlightable(text, lines.length) || !paintable(text) || visibleCount === 0) return null;
    if (lexerRef.current?.lang !== lang) lexerRef.current = new Lines(lang);
    return lexed(lexerRef.current, lines, visibleCount - 1);
  }, [text, lines, lang, visibleCount]);

  const remaining = lines.length - visibleCount;
  return (
    <div
      ref={box}
      class={"code-view" + (wrap ? " wrapped" : "")}
      data-font-size={String(size)}
      style={{ fontSize: `${size}px`, lineHeight: `${lineH}px` }}
    >
      <div class="code-view-lines">
        {lines.slice(0, visibleCount).map((ln, i) => (
          <div class="code-view-row" key={i}>
            <span class="code-view-num" aria-hidden="true">{i + 1}</span>
            <span class="code-view-code">{spans ? paint(ln, spans[i]) : ln}</span>
          </div>
        ))}
      </div>
      {remaining > 0 ? (
        <button type="button" class="btn code-view-more" onClick={() => setLimit((n) => n + CODE_VIEW_CHUNK)}>
          Show more ({remaining} more {remaining === 1 ? "line" : "lines"})
        </button>
      ) : null}
    </div>
  );
}
