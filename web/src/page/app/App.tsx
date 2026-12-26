// The new page: pairing, what the link says, and the layout for this width with all that stands over it.

import { render } from "preact";
import { useEffect, useMemo, useRef, useState } from "preact/hooks";
import { whoami } from "../../api.ts";
import { Core } from "../../net/core.ts";
import { Button, cx } from "../../ui/kit.tsx";
import { pairScreen } from "../../ui/pair.ts";
import { Unsent } from "../doc/Document.tsx";
import type { Parts } from "../parts.ts";
import { Palette } from "../screens/Palette.tsx";
import { isCovered, Page } from "../store/page.ts";
import { Approval } from "./Approval.tsx";
import { useBrowser, useLook } from "./browser.ts";
import { Compact } from "./Compact.tsx";
import { PageCtx, usePage, useShown, useUi } from "./context.ts";
import { Desktop } from "./Desktop.tsx";
import { LinkBar, useLinkSays } from "./LinkBar.tsx";
import { Drawers, Kept, Sheets, Toasts } from "./Over.tsx";

export function start(root: HTMLElement, parts: Parts): void {
  const core = new Core();
  render(<App core={core} parts={parts} />, root);
  core.start();
  void whoami(); // (the core gives the cookie another year then)
}

export function App({ core, parts }: { core: Core; parts: Parts }) {
  const page = useMemo(() => new Page(core, parts), [core, parts]);
  useEffect(() => () => page.dispose(), [page]);
  return <PageCtx.Provider value={page}><Whole /></PageCtx.Provider>;
}
function Whole() {
  const page = usePage(), isPaired = useShown((it) => it.link.is !== "unpaired"), hasViews = useShown(({ link, views }) => link.is === "live" || Object.keys(views).length > 0);
  useBrowser(page);
  useLook();
  return <>{!isPaired ? <Pair /> : hasViews ? <Main /> : <Loading />}<Toasts /></>;
}

function Main() {
  const isLive = useShown((it) => it.link.is === "live"), isPhone = useUi((it) => it.isPhone), isUnder = useUi(isCovered);
  return (
    <>
      <LinkBar />
      <Kept />
      <Unsent core={usePage().core} />
      {/* without a link the last views stay to be read, and nothing can be done with them */}
      <div class={cx("flex min-h-0 flex-1 flex-col", !isLive && "opacity-60")} inert={!isLive || isUnder} aria-busy={!isLive}>{isPhone ? <Compact /> : <Desktop />}</div>
      {isLive ? <><Drawers /><Palette /><Sheets /><Approval /></> : null}
    </>
  );
}

function Pair() {
  const { core } = usePage(), why = useShown((it) => it.link.why), box = useRef<HTMLDivElement>(null);
  useEffect(() => box.current!.replaceChildren(pairScreen(() => core.start())), [core]);
  return (
    <main class="flex min-h-0 flex-1 flex-col overflow-auto">
      {why ? <p role="status" class="px-6 pt-6 text-center text-md text-secondary">{why}</p> : null}
      <div class="flex flex-1" ref={box} />
    </main>
  );
}

const SLOW_MS = 8000;
/** Nothing is here to be shown yet. */
function Loading() {
  const says = useLinkSays(), [isSlow, set] = useState(false);
  useEffect(() => {
    const timer = window.setTimeout(() => set(true), SLOW_MS);
    return () => window.clearTimeout(timer);
  }, []);
  return (
    <main class="grid min-h-0 flex-1 place-items-center p-6" role="status">
      <div class="flex max-w-sm flex-col items-center gap-3 text-center text-md text-secondary">
        <p>{says?.words ?? "Connecting…"}</p>
        {says?.button ? <Button intent="primary" onClick={says.button.does}>{says.button.name}</Button> : isSlow ? <Button onClick={() => location.reload()}>Reload page</Button> : null}
      </div>
    </main>
  );
}
