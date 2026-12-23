// Zustand's own hook needs React: this is the same selector subscription over Preact.

import { useLayoutEffect, useReducer, useRef } from "preact/hooks";
import { app } from "./app.ts";
import type { State } from "./types.ts";

export function useApp<T>(select: (s: State) => T, equal: (a: T, b: T) => boolean = Object.is): T {
  const [, render] = useReducer((n: number) => n + 1, 0);
  const sel = useRef(select);
  sel.current = select;
  const now = select(app.getState());
  const held = useRef(now);
  if (!equal(held.current, now)) held.current = now;
  useLayoutEffect(() => {
    const check = () => {
      const next = sel.current(app.getState());
      if (equal(held.current, next)) return;
      held.current = next;
      render(0);
    };
    check(); // it may have moved between the render and here
    return app.subscribe(check);
  }, []);
  return held.current;
}

// For a selector that builds a list or an object: equal when its entries are the same.
export { shallow } from "zustand/vanilla/shallow";
