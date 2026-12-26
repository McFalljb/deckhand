// The bar with the oldest command that waits for the user's yes. **A yes is for what they read.** The words can change while the
// finger is on its way up, and then another button may be under it. So what was shown when it went down is what is decided, and if
// that isn't the row of now any more, `decide` does nothing.

import { useRef, useState } from "preact/hooks";
import { shallow } from "zustand/vanilla/shallow";
import { asks, type Confirm } from "../../net/asks.ts";
import { Button } from "../../ui/kit.tsx";
import { useStore } from "../use.ts";
import { useHost, usePage } from "./context.ts";

/** Those that this browser can say something to. The others stand among what needs the user, without a button. */
const answerable = (it: ReturnType<typeof asks>[number]): it is Confirm => it.kind === "confirm" && it.may !== "nothing_here";

export function Approval() {
  const page = usePage(), all = useStore(page.core.shown, (it) => asks(it).filter(answerable), shallow), first = all.at(0), host = useHost();
  const read = useRef<Confirm | null>(null), [deciding, set] = useState<Confirm | null>(null);
  if (!first) return null;
  const decides = async (yes: boolean) => {
    const it = read.current ?? first;
    read.current = null;
    set(it);
    page.tells(await page.core.decide(it, yes));
    set(null);
  };
  const { summary, detail } = first.row.asked, isBusy = deciding === first;
  return (
    <div role="alertdialog" aria-label="Confirm" onPointerDown={() => (read.current = first)} class="fixed inset-x-2 bottom-[calc(var(--safe-bottom)+8px)] z-50 mx-auto flex max-w-2xl flex-wrap items-center gap-2 rounded-lg border border-strong bg-elevated p-3 shadow-high">
      <div class="max-h-[40vh] min-w-0 flex-[1_1_220px] overflow-y-auto whitespace-pre-wrap break-words text-md">
        <p>{summary}</p>
        {detail ? <p class="text-sm text-secondary">{detail}</p> : null}
        {first.may === "only_no" ? <p class="text-sm text-muted">Only {host} itself can agree to this.</p> : null}
        {all.length > 1 ? <p class="text-sm text-muted">{all.length - 1} more after this</p> : null}
      </div>
      <Button isBusy={isBusy} onClick={() => void decides(false)}>Cancel</Button>
      {first.may === "yes_or_no" ? <Button intent="primary" isBusy={isBusy} onClick={() => void decides(true)}>Confirm</Button> : null}
    </div>
  );
}
