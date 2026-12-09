// Dedicated Atlas Page for desktop web and phone (Self-Improving Harness v2 parity).
// Mirrors the native Atlas Control Center with calm plain-English wording:
//   - Chat (Atlas terminal, or Start Atlas empty state)
//   - Inbox (pending proposals from proposal_list; local-Mac-only approval note)
//   - Instructions & Skills (instructions_get, skills_inventory, and pi-only runtime policies)
//   - Mods (Lua mods from mod_list; remote Disable/Revert, local-Mac-only Approve/Reload)
//   - Memory (memory_search, memory_open inline expansion, memory_rebuild)
//   - History & Safety (Emergency Pauses, Safety Dials, Dismissed list from rejection_list,
//     Adopted Native Files & Skills from adoption_list, and Change Log with one-click Undo)

import { useEffect, useRef, useState } from "preact/hooks";
import { tabKind } from "../state.ts";
import { shownSession, useApp } from "./ctx.ts";
import { Icon } from "./icons.tsx";
import { IconButton } from "./Sidebar.tsx";
import { JobsPanel } from "./Jobs.tsx";
import { TermPane, type TermHandle } from "./Term.tsx";
import { PhoneTerminal } from "./Phone.tsx";
import { agentName, toggleAtlas } from "./Bars.tsx";
import { ATLAS_START, atlasNeedsStart, atlasTabs } from "./phone.ts";
import { AtlasInboxPanel } from "./atlas/InboxPanel.tsx";
import { AtlasInstructionsPanel } from "./atlas/InstructionsPanel.tsx";
import { AtlasModsPanel } from "./atlas/ModsPanel.tsx";
import { AtlasMemoryPanel } from "./atlas/MemoryPanel.tsx";
import { AtlasHistoryPanel } from "./atlas/HistoryPanel.tsx";

export type AtlasTab = "chat" | "inbox" | "instructions" | "mods" | "memory" | "history";
export type AtlasViewId = "inbox" | "memory" | "skills_rules" | "mods" | "jobs" | "history_safety" | "insights";

export function normalizeAtlasView(view: string): AtlasViewId | null {
  switch (view) {
    case "inbox":
      return "inbox";
    case "memory":
      return "memory";
    case "skills_rules":
    case "instructions":
      return "skills_rules";
    case "mods":
      return "mods";
    case "jobs":
      return "jobs";
    case "history_safety":
    case "history":
      return "history_safety";
    case "insights":
      return "insights";
    default:
      return null;
  }
}

let pendingAtlasTab: AtlasTab | null = null;
const atlasTabListeners = new Set<(t: AtlasTab) => void>();

export function requestAtlasTab(next: AtlasTab): void {
  pendingAtlasTab = next;
  for (const fn of atlasTabListeners) fn(next);
}

export function AtlasSidebarButton({ compact }: { compact?: boolean }) {
  const app = useApp();
  const { store } = app;
  const name = agentName(app);
  const cs = store.session(shownSession(app));
  const active = app.phone ? !!app.overlay.atlas : app.route.screen !== "settings" && app.route.screen !== "usage" && (cs ? !!cs.home : !!store.homeOpen);
  const unread = Number(store.agent?.unread ?? 0);
  const home = store.session(store.homeSession);
  const tab = home ? (store.tabs(home.id).find((t) => tabKind(t) === "pi_tab") ?? store.tabs(home.id)[0]) : undefined;
  const working = tab?.agent === "working";
  const waiting = !!tab?.waiting;

  return (
    <button
      type="button"
      class={"atlas-sidebar-btn" + (active ? " active" : "") + (compact ? " compact" : "")}
      onClick={() => toggleAtlas(app)}
      aria-pressed={active ? "true" : "false"}
    >
      <Icon name="file-agent" size={15} />
      <span class="atlas-sidebar-label">{name}</span>
      <span class="spacer" />
      {waiting ? <span class="atlas-dot waiting" title="Needs you" /> : working ? <span class="atlas-dot working" title="Working" /> : null}
      {!active && unread > 0 ? <span class="atlas-unread-pill">{unread > 99 ? "99+" : unread}</span> : null}
    </button>
  );
}

// Standalone Atlas management view rendered inside a desktop pane (no duplicate header/tab bar)
// or inside the phone AtlasPage body.
export function AtlasViewPanel({
  view,
  phone,
  onInboxWaitingChange,
}: {
  view: string;
  phone?: boolean;
  onInboxWaitingChange?: (count: number) => void;
}) {
  const normalized = normalizeAtlasView(view);
  return (
    <div class="atlas-view-pane" data-atlas-view={normalized ?? view}>
      {normalized === "inbox" ? (
        <AtlasInboxPanel phone={phone} onWaitingChange={onInboxWaitingChange} />
      ) : normalized === "skills_rules" ? (
        <AtlasInstructionsPanel phone={phone} />
      ) : normalized === "mods" ? (
        <AtlasModsPanel phone={phone} />
      ) : normalized === "memory" ? (
        <AtlasMemoryPanel phone={phone} />
      ) : normalized === "jobs" ? (
        <AtlasJobsPanel />
      ) : normalized === "history_safety" ? (
        <AtlasHistoryPanel phone={phone} />
      ) : normalized === "insights" ? (
        <div class="pane-note">
          <Icon name="search" size={20} />
          <div>Insights & Problems is shown in Deckhand on your Mac.</div>
        </div>
      ) : (
        <div class="pane-note">
          <Icon name="file-agent" size={20} />
          <div>Unknown Atlas view: {view}</div>
        </div>
      )}
    </div>
  );
}

export function AtlasPage({ phone }: { phone?: boolean }) {
  const app = useApp();
  const { store } = app;
  const [tab, setTab] = useState<AtlasTab>(() => {
    const p = pendingAtlasTab;
    pendingAtlasTab = null;
    return p || "chat";
  });
  const [starting, setStarting] = useState(false);
  const [overviewWaiting, setOverviewWaiting] = useState<number | null>(null);
  const atlasTerm = useRef<TermHandle | null>(null);

  useEffect(() => {
    const onReq = (next: AtlasTab) => {
      pendingAtlasTab = null;
      setTab(next);
    };
    atlasTabListeners.add(onReq);
    return () => {
      atlasTabListeners.delete(onReq);
    };
  }, []);

  const name = agentName(app);
  const home = store.session(store.homeSession);
  const homeTab = home ? (store.tabs(home.id).find((t) => tabKind(t) === "pi_tab") ?? store.tabs(home.id)[0]) : undefined;
  const inboxWaiting = overviewWaiting !== null ? overviewWaiting : store.atlasPending;

  const closePage = () => {
    if (phone) app.setOverlay({ atlas: false });
    else app.run({ type: "set_home", open: false });
  };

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

      <div class="atlas-page-body">
        {tab === "chat" ? (
          <div class="atlas-chat-pane">
            {homeTab && !atlasNeedsStart(homeTab.status) ? (
              phone ? (
                <PhoneTerminal tab={homeTab} term={atlasTerm} inDrawer />
              ) : (
                <TermPane tabId={homeTab.id} attachable focused keyboard inDrawer />
              )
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

function AtlasJobsPanel() {
  return (
    <div class="atlas-jobs-pane">
      <JobsPanel />
    </div>
  );
}
