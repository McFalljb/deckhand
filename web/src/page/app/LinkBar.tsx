// What the user has to know of the link: why nothing can be done now, or that Deckhand is another version than this page. Each has
// its words and its one button.

import { Button } from "../../ui/kit.tsx";
import { Icon } from "../../app/icons.tsx";
import type { Core, Shown } from "../../net/core.ts";
import { Documents } from "../doc/documents.ts";
import { useStore } from "../use.ts";
import { usePage, useShown } from "./context.ts";

interface Says {
  readonly words: string;
  readonly button?: { readonly name: string; readonly does: () => void };
}
function says({ link, otherVersion }: Shown, core: Core): Says | null {
  const again = { name: "Try again", does: () => core.start() };
  const isLosing = core.hasUnsent(), outdated = (words: string): Says => ({ words: isLosing ? `${words} If you load this page anew, what you haven't sent is lost.` : words, button: { name: isLosing ? "Reload anyway" : "Reload page", does: () => core.reload() } });
  switch (link.is) {
    case "live":
      return otherVersion ? outdated("Deckhand was updated, and this page is from before that.") : null;
    case "away":
      return { words: ["Reconnecting…", link.why].filter(Boolean).join(" "), button: again };
    case "stopped": {
      const isOther = link.refusal?.code === "client_outdated" || link.refusal?.code === "core_outdated";
      const words = link.refusal?.message ?? "Deckhand ended the connection.";
      return isOther ? outdated(words) : { words, button: again };
    }
    default:
      return link.is === "connecting" ? { words: "Connecting…" } : null;
  }
}
export function useLinkSays(): Says | null {
  const { core, drafts } = usePage();
  useStore(drafts, (it) => it); // (what is unsent, here and of documents)
  useStore(Documents.get(core).all, (it) => it);
  return says(useShown((it) => it), core);
}

export function LinkBar() {
  const is = useLinkSays(), isLive = useShown((it) => it.link.is === "live");
  if (!is) return null;
  return (
    <div role="status" class="flex shrink-0 flex-wrap items-center gap-2 border-b border-default bg-elevated px-3 py-1 pt-(--safe-top) text-md">
      {isLive ? null : <Icon name="offline" size={16} />}
      <span class="min-w-0 flex-[1_1_200px] break-words">{is.words}</span>
      {is.button ? <Button onClick={is.button.does}>{is.button.name}</Button> : null}
    </div>
  );
}
