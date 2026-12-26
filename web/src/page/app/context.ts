// What every screen reaches: the page, and through it the core.

import { createContext } from "preact";
import { useContext } from "preact/hooks";
import { shallow } from "zustand/vanilla/shallow";
import type { Shown } from "../../net/core.ts";
import type { SessionId, TabId, Views } from "../../net/protocol.ts";
import { goesBy, placeOf, spaceIn, type Page, type Place, type Ui } from "../store/page.ts";
import type { Space } from "../store/select.ts";
import { useMayEver, useStore } from "../use.ts";

export const PageCtx = createContext<Page>(null as unknown as Page);
export const usePage = () => useContext(PageCtx);

export const useUi = <T>(select: (ui: Ui) => T): T => useStore(usePage().ui, select);
export const useShown = <T>(select: (shown: Shown) => T): T => useStore(usePage().core.shown, select);
/** A list or an object that is made here is the same one as long as what is in it is. */
export const useViews = <T>(select: (views: Views) => T): T => useStore(usePage().core.shown, ({ views }) => select(views), shallow);
/** What is on the screen now. */
export function usePlace(): Place {
  const going = useUi((it) => it.going);
  return useViews((views) => placeOf({ going }, views));
}
/** What is looked into on the page of the projects. */
export function useSpace(): Space | null {
  const space = useUi((it) => it.space);
  return useViews((views) => spaceIn({ space }, views));
}
/** What a press does that leads there. Nothing for a browser that may not go there: then it is only to be read. */
export function useGoes(session: SessionId | undefined, tab?: TabId): (() => void) | undefined {
  const page = usePage(), may = useMayEver(page.core, goesBy(tab));
  return session && may ? () => page.toSession(session, tab) : undefined;
}
export const useHost = (): string => useShown((it) => it.welcome?.core.name ?? "the computer");
