// The bar with the oldest command that waits for the user's yes. **A yes is for what they read.** So each question is a bar of its
// own, and another one over another link: a key that was put down on one can't be let go on the next. A finger can,
// for a browser gives its press to what lies there when it goes up. So a press with a pointer counts only for what that went down on.

import { useRef, useState } from "preact/hooks";
import { shallow } from "zustand/vanilla/shallow";
import { asks, isInBar, type Confirm } from "../../net/asks.ts";
import { Button } from "../../ui/kit.tsx";
import { useStore } from "../use.ts";
import { useHost, usePage } from "./context.ts";

/** Those that this browser can say something to. The others stand among what needs the user, without a button. */
export function Approval() {
  const all = useStore(usePage().core.shown, (it) => asks(it).filter(isInBar), shallow), first = all.at(0);
  if (!first) return null;
  const { row, link } = first;
  return <Bar key={`${row.ask} ${row.asked.token} ${link}`} it={first} after={all.length - 1} />;
}
function Bar({ it, after }: { it: Confirm; after: number }) {
  const page = usePage(), host = useHost(), wentDown = useRef<Confirm | null>(null), [isBusy, set] = useState(false), { summary, detail } = it.row.asked;
  const decides = (yes: boolean) => async (event: MouseEvent) => {
    const isPressed = !event.detail || wentDown.current === it;
    wentDown.current = null;
    // (what is first now may not be drawn yet)
    if (!isPressed || asks(page.core.shown.getState()).find(isInBar) !== it) return;
    set(true);
    await page.decides(it, yes);
    set(false);
  };
  return (
    <div role="alertdialog" aria-label="Confirm" onPointerDown={() => (wentDown.current = it)} class="fixed inset-x-2 bottom-[calc(var(--safe-bottom)+8px)] z-50 mx-auto flex max-w-2xl flex-wrap items-center gap-2 rounded-lg border border-strong bg-elevated p-3 shadow-high">
      <div class="max-h-[40vh] min-w-0 flex-[1_1_220px] overflow-y-auto whitespace-pre-wrap break-words text-md">
        <p>{summary}</p>
        {detail ? <p class="text-sm text-secondary">{detail}</p> : null}
        {it.may === "only_no" ? <p class="text-sm text-muted">Only {host} itself can agree to this.</p> : null}
        {after ? <p class="text-sm text-muted">{after} more after this</p> : null}
      </div>
      <Button isBusy={isBusy} onClick={decides(false)}>Cancel</Button>
      {it.may === "yes_or_no" ? <Button intent="primary" isBusy={isBusy} onClick={decides(true)}>Confirm</Button> : null}
    </div>
  );
}
