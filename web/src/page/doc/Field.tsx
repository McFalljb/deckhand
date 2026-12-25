// The text of a document to type in: a text area, and under it the same text in its colours, with the numbers of its lines. Only
// the text area is edited, selected and read aloud. The two are laid out alike to the pixel (editor.css), whether long lines go
// on in the next row (`wraps`) or not.
//
// What an input method still marks is in the text area, and in no document yet. Until it is done, nothing is written there.

import { useImperativeHandle, useLayoutEffect, useMemo, useReducer, useRef, useState } from "preact/hooks";
import type { Ref } from "preact";
import { difference, typedIn } from "./difference.ts";
import type { Document } from "./document.ts";
import { moved, transform } from "./edits.ts";
import { shown } from "./text.ts";
import { useStore } from "./use.ts";

/** What the editor around it does with it. */
export interface InField {
  focus(): void;
  /** Selects it, and brings it into view. */
  selects(from: number, to: number): void;
  readonly selection: { readonly from: number; readonly to: number };
}
/** What the colours of `doc.syntax` stand for, by their number: `deckhand-syntax` has the list. */
const TOKENS = ["plain", "comment", "keyword", "string", "escape", "number", "constant", "function", "type", "property", "attribute", "tag", "operator", "punctuation", "heading", "link"];
const ROW = 20; // px. (editor.css has it, too.)
/** So many rows are drawn above and below those in sight. A text that has no more than two times that is drawn whole. */
const ROOM = 64;

export function Field(props: { file: Document; isReadonly: boolean; wraps: boolean; label: string; field: Ref<InField> }) {
  const { file, isReadonly, wraps, label } = props;
  const text = useStore(file.state, (it) => it.layers!.text), colours = useStore(file.state, (it) => it.colours), selection = useStore(file.state, (it) => it.selection);
  const area = useRef<HTMLTextAreaElement>(null), mirror = useRef<HTMLDivElement>(null), gutter = useRef<HTMLDivElement>(null), sheet = useRef<HTMLDivElement>(null);
  /** What was in the field when it was last read or written. More than one thing can happen in it before the page is drawn again. */
  const had = useRef("");
  /** An input method holds letters in the field. */
  const isMarked = useRef(false);
  const [, draw] = useReducer((n: number) => n + 1, 0);
  const inField = useMemo(() => shown(text), [text]), lines = useMemo(() => inField.split("\n"), [inField]);

  // ---- the rows that are drawn

  const [near, setNear] = useState([0, 2 * ROOM]);
  const [first, last] = lines.length <= 2 * ROOM ? [0, lines.length] : near.map((row) => Math.min(row, lines.length));
  const follows = () => {
    const { current: field } = area, { current: under } = mirror;
    if (!field || !under) return;
    if (sheet.current) sheet.current.style.width = `${field.scrollWidth}px`;
    if (gutter.current) {
      // (a scroll bar below the text makes it lower)
      gutter.current.style.height = `${field.clientHeight}px`;
      gutter.current.scrollTop = field.scrollTop;
    }
    [under.scrollTop, under.scrollLeft] = [field.scrollTop, field.scrollLeft];
    if (lines.length <= 2 * ROOM) return;
    const top = wraps ? rowAt(under.children, field.scrollTop) : Math.floor(field.scrollTop / ROW), end = top + Math.ceil(field.clientHeight / ROW);
    if ((top < near[0] + ROOM / 4 && near[0] > 0) || end > near[1] - ROOM / 4) setNear([Math.max(0, top - ROOM), end + ROOM]);
  };
  const followsNow = useRef(follows);
  followsNow.current = follows;
  useLayoutEffect(follows, [inField, wraps, near]);
  useLayoutEffect(() => {
    const observer = new ResizeObserver(() => followsNow.current());
    observer.observe(area.current!);
    return () => observer.disconnect();
  }, []);

  const rows = useMemo(() => {
    let at = 0;
    return lines.map((line, n) => {
      const from = at;
      at += line.length + 1;
      if (!wraps && (n < first || n >= last)) return null;
      const isNear = n >= first && n < last;
      return (
        <div key={n}>
          {wraps ? <span class="ed-wrap-number">{n + 1}</span> : null}
          {(colours && isNear ? inColour(line, from, colours) : line) || " "}
        </div>
      );
    }).slice(...(wraps ? [0] : [first, last]));
  }, [lines, colours, wraps, first, last]);
  const numbers = useMemo(() => Array.from({ length: last - first }, (_, n) => <div key={first + n} class="ed-ln">{first + n + 1}</div>), [first, last]);
  const around = { paddingTop: first * ROW, paddingBottom: (lines.length - last) * ROW };

  // ---- the text area

  // What others wrote comes into it here, with the caret where that put it.
  useLayoutEffect(() => {
    const { current: field } = area;
    if (!field || isMarked.current) return;
    had.current = inField;
    if (field.value === inField) return;
    const { scrollTop, selectionDirection } = field;
    field.value = inField;
    field.setSelectionRange(selection.from, selection.to, selectionDirection);
    field.scrollTop = scrollTop;
  });
  useLayoutEffect(() => {
    const { current: field } = area, { from, to } = file.state.getState().selection;
    // (the tab was somewhere else meanwhile)
    field!.setSelectionRange(from, to);
    const selects = () => void (!isMarked.current && field!.value === shown(file.state.getState().layers?.text ?? "") && file.selects(selectionOf(field!)));
    // (Preact doesn't know the names of these events)
    const listens = Object.entries({ select: selects, selectionchange: selects, compositionstart: () => starts.current(), compositionend: (event: Event) => ends.current(event) });
    for (const [name, listener] of listens) field!.addEventListener(name, listener);
    return () => {
      for (const [name, listener] of listens) field!.removeEventListener(name, listener);
      file.isMarking = false;
    };
  }, [file]);

  /** Takes what the user did in the field since then. */
  const reads = (at: number) => {
    const field = area.current!, before = had.current, { from, to } = selectionOf(field), typed = typedIn(before, field.value, to), mine = typed ? [typed] : [];
    had.current = field.value;
    // (what others wrote meanwhile isn't in the field)
    const theirs = difference(before, shown(file.state.getState().layers!.text)), over = transform(theirs, mine, false);
    file.types(transform(mine, theirs, true), { from: moved(from, over, false), to: moved(to, over, false) }, at);
    draw(0);
  };
  const starts = useRef(() => {}), ends = useRef((_: Event) => {});
  starts.current = () => {
    isMarked.current = file.isMarking = true;
  };
  ends.current = (event) => {
    if (!isMarked.current) return;
    isMarked.current = file.isMarking = false;
    reads(event.timeStamp);
  };
  const input = (event: Event) => {
    if (!isMarked.current) reads(event.timeStamp);
  };

  useImperativeHandle(props.field, () => ({
    focus: () => area.current?.focus({ preventScroll: true }),
    selects(from, to) {
      const field = area.current!, line = inField.slice(0, from).split("\n").length - 1;
      field.setSelectionRange(from, to);
      file.selects({ from, to });
      const top = wraps ? (mirror.current!.children[line] as HTMLElement).offsetTop : line * ROW;
      if (top >= field.scrollTop && top + ROW <= field.scrollTop + field.clientHeight) return;
      [field.scrollTop, field.scrollLeft] = [Math.max(0, top - field.clientHeight / 2), 0];
      follows();
    },
    get selection() {
      return selectionOf(area.current!);
    },
  }));

  return (
    <div class="ed-editor-body" style={{ "--digits": `${`${lines.length}`.length}ch` }}>
      {wraps ? null : (
        <div class="ed-gutter" ref={gutter} aria-hidden="true">
          <div style={around}>{numbers}</div>
        </div>
      )}
      <div class="ed-code-stack">
        <div class={`ed-code-mirror${wraps ? " ed-wrap-lines" : ""}${colours ? " ed-painted" : ""}`} ref={mirror} aria-hidden="true">
          {wraps ? rows : (
            <div class="ed-code-sheet" ref={sheet}>
              <div style={around}>{rows}</div>
            </div>
          )}
        </div>
        <textarea
          ref={area}
          class="ed-code"
          spellcheck={false}
          aria-label={label}
          readOnly={isReadonly}
          wrap={wraps ? "soft" : "off"}
          style={{ whiteSpace: wraps ? "pre-wrap" : "pre" }}
          onInput={input}
          onScroll={follows}
        />
      </div>
    </div>
  );
}
const selectionOf = (field: HTMLTextAreaElement) => ({ from: field.selectionStart, to: field.selectionEnd });

/** Which of the rows, of whatever height, is at this place. */
function rowAt(rows: HTMLCollection, top: number): number {
  let from = 0, to = rows.length;
  while (from + 1 < to) {
    const half = (from + to) >>> 1;
    if ((rows[half] as HTMLElement).offsetTop <= top) from = half;
    else to = half;
  }
  return from;
}
function inColour(line: string, from: number, colours: Uint8Array) {
  const parts = [];
  for (let at = 0, end; at < line.length; at = end) {
    const colour = colours[from + at];
    for (end = at + 1; end < line.length && colours[from + end] === colour; end++);
    const part = line.slice(at, end);
    parts.push(colour ? <span class={`syn-${TOKENS[colour]}`}>{part}</span> : part);
  }
  return parts.length ? parts : null;
}
