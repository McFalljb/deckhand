// Atlas's page: the window's 5 tabs (src/core/home.odin ATLAS_PINNED_VIEWS, after Chat), this
// page's own (never the Mac's home_open), full screen on a phone and beside the sidebar on a desktop:
//   - Chat (Atlas terminal, or Start Atlas empty state)
//   - Inbox (pending proposals from proposal_list; local-Mac-only approval note): atlas/InboxPanel.tsx
//   - Memory (memory_list, memory_search, memory_open, memory_rebuild): atlas/MemoryPanel.tsx
//   - Insights & Problems (Cases with their Problem details, routing telemetry and the curator
//     inventory, rules hygiene): atlas/InsightsPanel.tsx
//   - Activity & Audit (safety meters, pauses, change log with Undo / Undo since, adoptions,
//     dismissed suggestions): atlas/ActivityPanel.tsx
// Pinned above the tabs on every tab: the Harness Health banner (only while paused) and the
// Receipts strip (only with a verified fix): atlas/Pinned.tsx. The views the window moved out of
// Atlas (skills_rules, mods, jobs: still names a saved workspace or an older core may give a tab)
// say they are at the Mac.

import { useEffect, useRef, useState } from "preact/hooks";
import { tabKind } from "../state.ts";
import { useApp } from "./ctx.ts";
import { Icon } from "./icons.tsx";
import { IconButton } from "./Sidebar.tsx";
import type { TermHandle } from "./Term.tsx";
import { PhoneTerminal } from "./Phone.tsx";
import { agentName } from "./Bars.tsx";
import { ATLAS_START, atlasNeedsStart, atlasTabs } from "./phone.ts";
import { AtlasInboxPanel } from "./atlas/InboxPanel.tsx";
import { AtlasMemoryPanel } from "./atlas/MemoryPanel.tsx";
import { AtlasInsightsPanel } from "./atlas/InsightsPanel.tsx";
import { AtlasActivityPanel } from "./atlas/ActivityPanel.tsx";
import { AtlasPinned } from "./atlas/Pinned.tsx";
import { clearAtlasHarnessMergePreview } from "./atlas/harness.ts";

export type AtlasTab = "chat" | "inbox" | "memory" | "insights" | "history";

// One Atlas view: in the Atlas session's view tab, or the body of Atlas's page.
export function AtlasViewPanel({
  view,
  phone,
  onInboxWaitingChange,
}: {
  view: string;
  phone?: boolean;
  onInboxWaitingChange?: (count: number) => void;
}) {
  return (
    <div class="atlas-view-pane" data-atlas-view={view}>
      {view === "inbox" ? (
        <AtlasInboxPanel phone={phone} onWaitingChange={onInboxWaitingChange} />
      ) : view === "memory" ? (
        <AtlasMemoryPanel phone={phone} />
      ) : view === "insights" ? (
        <AtlasInsightsPanel />
      ) : view === "history_safety" || view === "history" ? (
        <AtlasActivityPanel />
      ) : (
        <div class="pane-note">
          <Icon name="file-agent" size={20} />
          <div>This view shows in the Deckhand window, at the Mac.</div>
        </div>
      )}
    </div>
  );
}

export function AtlasPage({ phone }: { phone?: boolean }) {
  const app = useApp();
  const { store } = app;
  useEffect(() => {
    clearAtlasHarnessMergePreview(app.link);
    return () => clearAtlasHarnessMergePreview(app.link);
  }, [app.link]);
  const [tab, setTab] = useState<AtlasTab>("chat");
  const [starting, setStarting] = useState(false);
  const [overviewWaiting, setOverviewWaiting] = useState<number | null>(null);
  const atlasTerm = useRef<TermHandle | null>(null);

  const name = agentName(app);
  const home = store.session(store.homeSession);
  const homeTab = home ? (store.tabs(home.id).find((t) => tabKind(t) === "pi_tab") ?? store.tabs(home.id)[0]) : undefined;
  const inboxWaiting = overviewWaiting !== null ? overviewWaiting : store.atlasPending;

  const closePage = () => app.setOverlay({ atlas: false });

  return (
    <section class={"atlas-page" + (phone ? " phone" : "")} aria-label={name}>
      <header class="atlas-page-head">
        <span class="atlas-page-brand">
          <Icon name="file-agent" size={16} />
          <span class="pop-title">{name}</span>
        </span>
        <div class="segmented atlas-page-tabs" role="tablist">
          {atlasTabs(!!phone).map(([id, label]) => (
            <button key={id} type="button" role="tab" aria-selected={tab === id ? "true" : "false"} class={tab === id ? "on" : ""} onClick={() => setTab(id)}>
              {id === "inbox" && inboxWaiting > 0 ? `${label} (${inboxWaiting})` : label}
            </button>
          ))}
        </div>
        <span class="spacer" />
        <IconButton small={!phone} icon="close" label={`Close ${name}`} run={closePage} />
      </header>
      <AtlasPinned />

      <div class="atlas-page-body">
        {tab === "chat" ? (
          <div class="atlas-chat-pane">
            {homeTab && !atlasNeedsStart(homeTab.status) ? (
              <PhoneTerminal tab={homeTab} term={atlasTerm} inDrawer />
            ) : (
              <div class="empty atlas-start">
                <Icon name="file-agent" size={28} />
                <p>{name} is not running yet.</p>
                <button
                  type="button"
                  class="btn primary"
                  disabled={starting}
                  onClick={() => {
                    setStarting(true);
                    app.run(ATLAS_START).finally(() => setStarting(false));
                  }}
                >
                  {starting ? `Starting ${name}…` : `Start ${name}`}
                </button>
              </div>
            )}
          </div>
        ) : (
          <AtlasViewPanel view={tab} phone={phone} onInboxWaitingChange={setOverviewWaiting} />
        )}
      </div>
    </section>
  );
}
