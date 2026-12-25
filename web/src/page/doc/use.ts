import type { StoreApi } from "zustand/vanilla";
import { useLayoutEffect, useReducer, useRef } from "preact/hooks";

/** A part of a store, drawn again when it is another one. */
export function useStore<S, T>(store: StoreApi<S>, select: (state: S) => T): T {
  const [, draw] = useReducer((n: number) => n + 1, 0);
  const now = select(store.getState()), last = useRef({ select, now });
  last.current = { select, now };
  useLayoutEffect(() => {
    const check = () => void (Object.is(last.current.select(store.getState()), last.current.now) || draw(0));
    check(); // (it may have moved since it was drawn)
    return store.subscribe(check);
  }, [store]);
  return now;
}
