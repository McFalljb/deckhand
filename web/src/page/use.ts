// How a screen reads a store, and asks what this browser may do: the one place for both.

import type { StoreApi } from "zustand/vanilla";
import { useLayoutEffect, useReducer, useRef } from "preact/hooks";
import { can, type Core } from "../net/core.ts";
import type { CommandName } from "../net/protocol.ts";

/** A part of a store, drawn again when it is another one. `equal`: `shallow` for a list or an object that is made here. */
export function useStore<S, T>(store: StoreApi<S>, select: (state: S) => T, equal: (one: T, other: T) => boolean = Object.is): T {
  const [, draw] = useReducer((n: number) => n + 1, 0);
  const now = select(store.getState()), last = useRef({ select, now, equal });
  last.current = { select, now, equal };
  useLayoutEffect(() => {
    const check = () => void (last.current.equal(last.current.select(store.getState()), last.current.now) || draw(0));
    check(); // (it may have moved since it was drawn)
    return store.subscribe(check);
  }, [store]);
  return now;
}
/** Whether this browser may run the command now. Drawn again when that is another one. */
export const useCan = (core: Core, command: CommandName): boolean => useStore(core.shown, (it) => can(it, command));
/** Whether it may once its link is back. */
export const useMayEver = (core: Core, command: CommandName): boolean => useStore(core.shown, (it) => can({ ...it, link: { ...it.link, is: "live" } as typeof it.link }, command));
