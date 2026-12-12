// Atlas › Memory: browse (memory_list) and search (memory_search, memory_open, memory_rebuild).

import { useEffect, useRef, useState } from "preact/hooks";
import { useApp } from "../ctx.ts";
import { useAtlasOverview } from "./overview.ts";
import { Windowed, type WItem } from "../Windowed.tsx";
import {
  type MemoryHit,
  type MemorySearchData,
  type MemoryBrowseItem,
  type MemoryCapacities,
  type MemoryListData,
} from "./shared.ts";

export function AtlasMemoryPanel({ phone }: { phone?: boolean }) {
  const app = useApp();
  const { store } = app;
  const [memMode, setMemMode] = useState<"browse" | "search">("browse");
  const [memTier, setMemTier] = useState<"" | "loaded" | "recall">("");
  const [memBrowseItems, setMemBrowseItems] = useState<MemoryBrowseItem[]>([]);
  const [memBrowseTotal, setMemBrowseTotal] = useState(0);
  const [memBrowseHasMore, setMemBrowseHasMore] = useState(false);
  const [memBrowseCursor, setMemBrowseCursor] = useState("");
  const [memCaps, setMemCaps] = useState<MemoryCapacities | null>(null);
  const [memBrowseLoading, setMemBrowseLoading] = useState(false);
  const [memBrowseErr, setMemBrowseErr] = useState("");
  const [memSelectedId, setMemSelectedId] = useState<string>("");
  const [query, setQuery] = useState("");
  const [memHits, setMemHits] = useState<MemoryHit[]>([]);
  const [memNote, setMemNote] = useState("");
  const [memSearched, setMemSearched] = useState(false);
  const [memBusy, setMemBusy] = useState(false);
  const [openHitId, setOpenHitId] = useState<string | null>(null);
  const [openHitBody, setOpenHitBody] = useState("");
  const searchSeqRef = useRef(0);
  const openSeqRef = useRef(0);
  const browseSeqRef = useRef(0);
  const pendingReset = useRef<{ tier: string; sync: number; undoGen: number } | null>(null);
  const memorySyncGen = store.memorySyncGen;
  const { undoGen } = useAtlasOverview(app);

  const loadMemoryBrowse = async (reset: boolean, tierOverride?: "" | "loaded" | "recall") => {
    const tier = tierOverride !== undefined ? tierOverride : memTier;
    // A sync can reach the store before the render that reports it. Share only a
    // reset sent with that same sync and Undo already observed, never a later sync.
    const sync = store.memorySyncGen;
    const pending = pendingReset.current;
    if (reset && pending?.tier === tier && pending.sync === sync && pending.undoGen === undoGen) return;
    pendingReset.current = reset ? { tier, sync, undoGen } : null;
    const seq = ++browseSeqRef.current;
    const after = reset ? "" : memBrowseCursor;
    setMemBrowseLoading(true);
    const cmd: Record<string, unknown> = { type: "memory_list", limit: 100 };
    if (tier) cmd.tier = tier;
    if (after) cmd.after = after;
    const r = await app.link.run(cmd); // list failures show inline, including a refresh after Undo
    if (seq !== browseSeqRef.current) return;
    pendingReset.current = null;
    setMemBrowseLoading(false);
    if (!r.ok) {
      setMemBrowseErr(r.error || "Could not load memory entries");
      return;
    }
    const d = (r.data || {}) as MemoryListData;
    const nextItems = Array.isArray(d.items) ? d.items : [];
    const merged: MemoryBrowseItem[] = [];
    const seen = new Set<string>();
    for (const it of reset ? nextItems : [...memBrowseItems, ...nextItems]) {
      if (!it.id || seen.has(it.id)) continue;
      seen.add(it.id);
      merged.push(it);
    }
    setMemBrowseItems(merged);
    setMemBrowseTotal(Number(d.total ?? merged.length));
    setMemBrowseHasMore(!!d.has_more);
    setMemBrowseCursor(String(d.next_cursor || ""));
    if (d.capacities) {
      setMemCaps({
        user_used: Number(d.capacities.user_used ?? 0),
        user_cap: Number(d.capacities.user_cap ?? 1500),
        memory_used: Number(d.capacities.memory_used ?? 0),
        memory_cap: Number(d.capacities.memory_cap ?? 4000),
      });
    }
    setMemBrowseErr("");
    if (reset) {
      setMemSelectedId((cur) => (cur && merged.some((it) => it.id === cur) ? cur : ""));
    }
  };

  useEffect(() => {
    // Discard pre-Undo reads without submitting any unfinished search text.
    browseSeqRef.current++;
    pendingReset.current = null;
    setMemCaps(null);
    searchSeqRef.current++;
    openSeqRef.current++;
    setMemBrowseItems([]);
    setMemBrowseTotal(0);
    setMemBrowseHasMore(false);
    setMemHits([]);
    setMemNote("");
    setMemBusy(false);
    setMemSearched(false);
    setOpenHitId(null);
    setOpenHitBody("");
  }, [undoGen]);
  useEffect(() => {
    if (memMode === "browse") void loadMemoryBrowse(true);
  }, [memMode, memorySyncGen, undoGen]);

  const runSearch = async (e?: Event) => {
    e?.preventDefault();
    const q = query.trim();
    if (!q) return;
    const seq = ++searchSeqRef.current;
    openSeqRef.current += 1;
    setMemBusy(true);
    setMemSearched(true);
    setOpenHitId(null);
    setOpenHitBody("");
    const r = await app.run({ type: "memory_search", query: q, limit: 20 });
    if (seq !== searchSeqRef.current) return;
    setMemBusy(false);
    if (!r.ok) {
      setMemNote(r.error || "Memory search failed");
      setMemHits([]);
      return;
    }
    const d = (r.data || {}) as MemorySearchData;
    setMemHits(Array.isArray(d.hits) ? d.hits : []);
    setMemNote(d.note || "");
  };

  const toggleHit = async (id: string) => {
    if (openHitId === id) {
      openSeqRef.current += 1;
      setOpenHitId(null);
      setOpenHitBody("");
      return;
    }
    const seq = ++openSeqRef.current;
    setOpenHitId(id);
    setOpenHitBody("Loading…");
    const r = await app.run({ type: "memory_open", id, before: 3, after: 3 });
    if (seq !== openSeqRef.current) return;
    if (!r.ok) {
      setOpenHitBody(r.error || "Could not open hit");
      return;
    }
    const d = (r.data || {}) as { content?: string };
    setOpenHitBody(String(d.content || ""));
  };

  const rebuildIndex = async () => {
    const r = await app.run({ type: "memory_rebuild", full: false });
    if (!r.ok) app.toast(r.error || "Memory rebuild failed", true);
    else app.toast("Memory index rebuilt");
  };

  return (
          <div class="atlas-mem-pane">
            <div class="atlas-panel-scroll">
              <div class="atlas-card-row">
                <div class="segmented" role="tablist" aria-label="Memory view">
                  <button
                    type="button"
                    role="tab"
                    aria-selected={memMode === "browse" ? "true" : "false"}
                    class={memMode === "browse" ? "on" : ""}
                    onClick={() => setMemMode("browse")}
                  >
                    What Atlas knows
                  </button>
                  <button
                    type="button"
                    role="tab"
                    aria-selected={memMode === "search" ? "true" : "false"}
                    class={memMode === "search" ? "on" : ""}
                    onClick={() => setMemMode("search")}
                  >
                    Search
                  </button>
                </div>
                <span class="spacer" />
                {memMode === "browse" ? (
                  <>
                    <button
                      type="button"
                      class="btn small"
                      disabled={memBrowseLoading}
                      onClick={() => void loadMemoryBrowse(true)}
                    >
                      {memBrowseLoading ? "Refreshing…" : "Refresh"}
                    </button>
                    <span class="muted small">Manage on your Mac</span>
                  </>
                ) : null}
              </div>

              {memMode === "browse" ? (
                <>
                  {memCaps && <div class="atlas-mem-meters">
                    {(
                      [
                        ["User profile (USER.md)", memCaps.user_used, memCaps.user_cap || 1500],
                        ["Long-term memory (MEMORY.md)", memCaps.memory_used, memCaps.memory_cap || 4000],
                      ] as const
                    ).map(([label, used, cap]) => {
                      const pct = Math.min(100, Math.round((used / Math.max(1, cap)) * 100));
                      return (
                        <div key={label} class="atlas-card atlas-mem-meter">
                          <div class="atlas-card-row">
                            <span class="small">{label}</span>
                            <span class="spacer" />
                            <span class="muted small">
                              {used.toLocaleString()} / {cap.toLocaleString()}
                            </span>
                          </div>
                          <div class="atlas-mem-bar">
                            <div class="atlas-mem-bar-fill" style={{ width: `${pct}%` }} />
                          </div>
                        </div>
                      );
                    })}
                  </div>}

                  <div class="atlas-card-row">
                    <div class="segmented" role="group" aria-label="Memory tier filter">
                      {(
                        [
                          ["", "All"],
                          ["loaded", "Every session"],
                          ["recall", "Only when relevant"],
                        ] as const
                      ).map(([t, lbl]) => (
                        <button
                          key={t || "all"}
                          type="button"
                          aria-pressed={memTier === t ? "true" : "false"}
                          class={memTier === t ? "on" : ""}
                          onClick={() => {
                            setMemTier(t);
                            void loadMemoryBrowse(true, t);
                          }}
                        >
                          {lbl}
                        </button>
                      ))}
                    </div>
                    <span class="spacer" />
                    <span class="muted small">{memBrowseTotal.toLocaleString()} entries</span>
                  </div>

                  {memBrowseErr ? <p class="muted small">{memBrowseErr}</p> : null}

                  {(() => {
                    const loaded = memBrowseItems.filter((it) => it.tier === "loaded");
                    const recall = memBrowseItems.filter((it) => it.tier !== "loaded");
                    const wItems: WItem[] = [];
                    if (loaded.length > 0) {
                      wItems.push({
                        key: "hdr:loaded",
                        h: 32,
                        draw: () => <div class="atlas-mem-sec-hdr small">Every session ({loaded.length})</div>,
                      });
                      for (const it of loaded) {
                        const sel = it.id === memSelectedId;
                        wItems.push({
                          key: it.id,
                          h: 34,
                          draw: () => (
                            <button
                              type="button"
                              class={"atlas-mem-row" + (sel ? " on" : "")}
                              onClick={() => setMemSelectedId(it.id)}
                            >
                              <span class="atlas-tag">{it.kind || "fact"}</span>
                              {it.locked ? <span class="atlas-tag">locked</span> : null}
                              <span class="atlas-mem-row-text">{it.preview}</span>
                              <span class="muted small">{it.source}</span>
                            </button>
                          ),
                        });
                      }
                    }
                    if (recall.length > 0) {
                      wItems.push({
                        key: "hdr:recall",
                        h: 32,
                        draw: () => <div class="atlas-mem-sec-hdr small">Only when relevant ({recall.length})</div>,
                      });
                      for (const it of recall) {
                        const sel = it.id === memSelectedId;
                        wItems.push({
                          key: it.id,
                          h: 34,
                          draw: () => (
                            <button
                              type="button"
                              class={"atlas-mem-row" + (sel ? " on" : "")}
                              onClick={() => setMemSelectedId(it.id)}
                            >
                              <span class="atlas-tag">{it.kind || "fact"}</span>
                              {it.locked ? <span class="atlas-tag">locked</span> : null}
                              <span class="atlas-mem-row-text">{it.preview}</span>
                              <span class="muted small">{it.source}</span>
                            </button>
                          ),
                        });
                      }
                    }
                    if (memBrowseHasMore) {
                      wItems.push({
                        key: "act:more",
                        h: 36,
                        draw: () => (
                          <button
                            type="button"
                            class="btn small atlas-mem-more"
                            disabled={memBrowseLoading}
                            onClick={() => void loadMemoryBrowse(false)}
                          >
                            {memBrowseLoading ? "Loading…" : "Load more…"}
                          </button>
                        ),
                      });
                    }
                    if (wItems.length === 0 && memBrowseErr) return null;
                    return wItems.length === 0 && !memBrowseLoading ? (
                      <p class="muted small">No memory entries yet. Atlas will show what it remembers here.</p>
                    ) : (
                      <div class="atlas-card atlas-mem-list">
                        <Windowed items={wItems} />
                      </div>
                    );
                  })()}
                </>
              ) : (
                <>
                  <form class="atlas-search-form" onSubmit={(e) => void runSearch(e)}>
                    <input
                      type="search"
                      class="atlas-search-input"
                      placeholder="Search transcripts, memory, skills…"
                      value={query}
                      onInput={(e) => setQuery((e.target as HTMLInputElement).value)}
                    />
                    <button type="submit" class="btn primary small" disabled={memBusy}>
                      {memBusy ? "Searching…" : "Search"}
                    </button>
                    <button type="button" class="btn small" onClick={() => void rebuildIndex()}>
                      Rebuild Index
                    </button>
                  </form>
                  {memNote ? <p class="muted small">{memNote}</p> : null}
                  {!memSearched ? (
                    <p class="muted small">Search Atlas's local index across Claude Code, pi, and Codex transcripts, memory notes, and skills.</p>
                  ) : memHits.length === 0 && !memBusy ? (
                    <p class="muted small">No matching memory hits.</p>
                  ) : (
                    <div class="atlas-list">
                      {memHits.map((hit) => {
                        const open = openHitId === hit.id;
                        return (
                          <div key={hit.id} class={"atlas-card clickable" + (open ? " open" : "")} onClick={() => void toggleHit(hit.id)}>
                            <div class="atlas-card-row">
                              <span class="atlas-tag">{hit.harness || hit.kind}</span>
                              <span class="muted small">{hit.date}</span>
                              <span class="spacer" />
                              <span class="muted small">{open ? "▾" : "▸"}</span>
                            </div>
                            {hit.title ? <strong class="atlas-card-title">{hit.title}</strong> : null}
                            <div class="small">{hit.excerpt}</div>
                            {open ? <pre class="atlas-mem-body">{openHitBody}</pre> : null}
                          </div>
                        );
                      })}
                    </div>
                  )}
                </>
              )}
            </div>

            {memMode === "browse" ? (
              <div class="atlas-mem-detail-dock">
                {(() => {
                  const selected = memBrowseItems.find((it) => it.id === memSelectedId);
                  if (!selected) {
                    return (
                      <div class="atlas-card atlas-mem-detail">
                        <div class="muted small">
                          {phone
                            ? "Select a memory entry above to inspect it. Manage in Deckhand on your Mac (click Take Back there first)."
                            : "Select a memory entry above to inspect it. Manage on your Mac."}
                        </div>
                      </div>
                    );
                  }
                  return (
                    <div class="atlas-card atlas-mem-detail">
                      <div class="atlas-card-row">
                        <span class="atlas-tag">{selected.kind || "fact"}</span>
                        <span class="atlas-tag">src:{selected.source || "agent"}</span>
                        {selected.project ? <span class="atlas-tag">{selected.project}</span> : null}
                        {selected.locked ? <span class="atlas-tag">locked</span> : null}
                        <span class="spacer" />
                        <span class="muted small">
                          {selected.file}:{selected.line} · v{selected.version} · {selected.line_chars} chars
                        </span>
                      </div>
                      <div class="small">{selected.text}</div>
                      <div class="muted small">
                        {phone
                          ? "Manage in Deckhand on your Mac (click Take Back there to lock, move, forget, or edit)."
                          : "Manage on your Mac (lock, move, forget, or edit in Deckhand)."}
                      </div>
                    </div>
                  );
                })()}
              </div>
            ) : null}
          </div>
  );
}
