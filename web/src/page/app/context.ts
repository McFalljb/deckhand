// What every screen reaches: the page, and through it the core.

import { createContext } from "preact";
import { useContext } from "preact/hooks";
import { shallow } from "zustand/vanilla/shallow";
import type { Shown } from "../../net/core.ts";
import type { Views } from "../../net/protocol.ts";
import { placeOf, type Page, type Place, type Ui } from "../store/page.ts";
import { useStore } from "../use.ts";

export const PageCtx = createContext<Page>(null as unknown as Page);
export const usePage = () => useContext(PageCtx);

export const useUi = <T>(select: (ui: Ui) => T): T => useStore(usePage().ui, select);
export const useShown = <T>(select: (shown: Shown) => T): T => useStore(usePage().core.shown, select);
/** A list or an object that is made here is the same one as long as what is in it is. */
export const useViews = <T>(select: (views: Views) => T): T => useStore(usePage().core.shown, ({ views }) => select(views), shallow);
/** What is on the screen now. */
export function usePlace(): Place {
  const ui = useStore(usePage().ui, (it) => it);
  return useViews((views) => placeOf(ui, views));
}
export const useHost = (): string => useShown((it) => it.welcome?.core.name ?? "the computer");
