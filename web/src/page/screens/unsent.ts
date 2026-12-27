// Local form drafts that live inside a screen: held so the page doesn't reload over unsent typing,
// and cleared whenever the pairing ends or the core starts a new store.

import { useEffect, useRef } from "preact/hooks";
import type { Core } from "../../net/core.ts";

export function useUnsent(core: Core, isDirty: boolean, onClear: () => void): void {
  const dirty = useRef(isDirty), clear = useRef(onClear);
  dirty.current = isDirty;
  clear.current = onClear;
  useEffect(() => {
    const offUnsent = core.holdsUnsent(() => dirty.current);
    const offShown = core.shown.subscribe(({ welcome, link }, before) => {
      const unpaired = (!welcome && before.welcome) || (link.is === "unpaired" && before.link.is !== "unpaired");
      const newStore = welcome && before.welcome && welcome.store_epoch !== before.welcome.store_epoch;
      if (unpaired || newStore) clear.current();
    });
    return () => {
      offUnsent();
      offShown();
    };
  }, [core]);
}
