import { useEffect, useRef } from "preact/hooks";

/** The places of a text in another one. (The first is right after the one before: they don't overlap.) */
export function places(text: string, of: string): number[] {
  const out: number[] = [];
  for (let at = of ? text.indexOf(of) : -1; at >= 0; at = text.indexOf(of, at + of.length)) out.push(at);
  return out;
}
/** The one to go to from here: around the end, too. */
export function nextOf(all: readonly number[], from: number, to: number, back: boolean): number | undefined {
  if (!back) return all.find((at) => at >= to) ?? all[0];
  const before = all.filter((at) => at < from);
  return (before.length ? before : all)[(before.length || all.length) - 1];
}

/** Looks for a text in the document. `asked`: another number each time that the user wants to type here. `goes`: to the next one, or
 *  to the one before. */
export function Find(props: { text: string; asked: number; found: number; looksFor: (text: string) => void; goes: (back: boolean) => void; closes: () => void }) {
  const field = useRef<HTMLInputElement>(null);
  useEffect(() => field.current?.focus(), [props.asked]);
  const key = (event: KeyboardEvent) => {
    if (event.key !== "Enter" && event.key !== "Escape") return;
    event.preventDefault();
    if (event.key === "Enter") props.goes(event.shiftKey);
    else props.closes();
  };
  return (
    <div class="ed-find" role="search">
      <input ref={field} class="ed-find-input" aria-label="Find in document" value={props.text} onInput={(event) => props.looksFor(event.currentTarget.value)} onKeyDown={key} />
      <span class="ed-muted" aria-live="polite">{props.text ? `${props.found} found` : ""}</span>
      <button type="button" class="ed-btn" onClick={() => props.goes(true)}>Previous</button>
      <button type="button" class="ed-btn" onClick={() => props.goes(false)}>Next</button>
      <button type="button" class="ed-btn" aria-label="Close find" onClick={props.closes}>×</button>
    </div>
  );
}
