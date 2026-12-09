// Settings › Instructions in a browser (the window's src/ui_settings_instructions.odin), read-only:
// instructions_get is a browser's to read; instructions_set and instructions_adopt are refused to a
// browser (WEB_REFUSED), so editing, modes and adopting are at the Mac.

import { useEffect, useRef, useState } from "preact/hooks";
import { useApp } from "../ctx.ts";
import {
  computeContextBudget,
  effectiveLayersForHarness,
  formatBytes,
  harnessLabel,
  harnessOverrideFilename,
  harnessShortLabel,
  overrideModeLabel,
  parseInstructionsData,
  SUPPORTED_HARNESSES,
  type InstructionsData,
  type SupportedHarness,
} from "../atlas_customization.ts";
import { warnLine } from "../atlas/shared.ts";
import { RefreshBar } from "./RefreshBar.tsx";

export function InstructionsPage() {
  const app = useApp();
  const [instructions, setInstructions] = useState<InstructionsData | null>(null);
  const [previewHarness, setPreviewHarness] = useState<SupportedHarness>("pi");
  const [loading, setLoading] = useState(false);
  const [err, setErr] = useState("");
  const seq = useRef(0);
  const load = async () => {
    const n = ++seq.current;
    setLoading(true);
    const r = await app.link.run({ type: "instructions_get" });
    if (n !== seq.current) return;
    setLoading(false);
    if (!r.ok) return setErr(r.error || "Could not load instructions");
    setErr("");
    setInstructions(parseInstructionsData(r.data));
  };
  useEffect(() => {
    void load();
  }, []);
  if (!instructions) return <RefreshBar loading={loading} err={err} load={load} empty={loading ? "" : "Instructions data is not available yet."} />;
  const g = instructions.global;
  const activeH = instructions.harnesses[previewHarness];
  const budget = computeContextBudget(instructions, previewHarness);
  const layers = effectiveLayersForHarness(instructions, previewHarness);
  return (
    <div class="atlas-panel-scroll set-readonly">
      <RefreshBar loading={loading} err={err} load={load} />
      <div class="atlas-card">
        <div class="atlas-card-row">
          <strong class="atlas-card-title">Global (AGENTS.md)</strong>
          <span class="atlas-tag">{g.exists && g.bytes > 0 ? "Configured" : "Empty"}</span>
          <span class="spacer" />
          <span class="muted small">
            {g.lines.toLocaleString()} {g.lines === 1 ? "line" : "lines"} · {formatBytes(g.bytes)} · ~{g.estimated_tokens.toLocaleString()} tokens
          </span>
        </div>
        {g.path ? <div class="muted small mono atlas-path-line">{g.path}</div> : null}
      </div>

      <div class="atlas-card">
        <div class="atlas-card-row">
          <strong class="atlas-card-title">Per-Harness Overrides</strong>
          <span class="spacer" />
          <span class="muted small">Manage modes &amp; edit on your Mac</span>
        </div>
        <div class="atlas-kv-list">
          {SUPPORTED_HARNESSES.map((h) => {
            const info = instructions.harnesses[h];
            return (
              <div key={h} class="atlas-kv atlas-kv-wrap">
                <div class="atlas-card-row">
                  <span>{harnessLabel(h)}</span>
                  <span class="atlas-tag">{overrideModeLabel(info.mode)}</span>
                  {info.override_exists ? (
                    <span class="muted small mono">{harnessOverrideFilename(h)}</span>
                  ) : null}
                </div>
                <div class="atlas-card-row">
                  {info.hook_cap_warning ? <span class="atlas-tag warn">Near/over hook cap</span> : null}
                  {info.duplicate_warning ? <span class="atlas-tag warn">Native file also present</span> : null}
                  <span class="muted small">
                    {formatBytes(info.effective_bytes)} · ~{info.estimated_tokens.toLocaleString()} tok
                  </span>
                </div>
              </div>
            );
          })}
        </div>
      </div>
      <div class={"atlas-card" + (budget.level !== "ok" ? " warn" : "")}>
        <div class="atlas-card-row">
          <strong class="atlas-card-title">Effective Preview</strong>
          <span class="spacer" />
          <div class="segmented" role="tablist" aria-label="Effective preview harness">
            {SUPPORTED_HARNESSES.map((h) => (
              <button
                key={h}
                type="button"
                role="tab"
                aria-selected={previewHarness === h ? "true" : "false"}
                class={previewHarness === h ? "on" : ""}
                onClick={() => setPreviewHarness(h)}
              >
                {harnessShortLabel(h)}
              </button>
            ))}
          </div>
        </div>

        <div class="atlas-layers">
          <div class="muted small">Composed layers:</div>
          <ol class="atlas-layer-list small">
            {layers.map((layer, idx) => (
              <li key={idx}>{layer}</li>
            ))}
          </ol>
        </div>

        <div class="atlas-context-meter">
          <div class="atlas-card-row">
            <span class="small">Estimated Effective Context ({harnessShortLabel(previewHarness)})</span>
            {budget.level === "over" ? (
              <span class="atlas-tag warn">Over cap</span>
            ) : budget.level === "warn" ? (
              <span class="atlas-tag warn">High context</span>
            ) : null}
            <span class="spacer" />
            <span class="muted small">
              {formatBytes(budget.effectiveBytes)} / {formatBytes(budget.capBytes)} · ~{budget.estimatedTokens.toLocaleString()} tokens
            </span>
          </div>
          <div class="atlas-mem-bar">
            <div
              class={"atlas-mem-bar-fill" + (budget.level === "over" ? " over" : budget.level === "warn" ? " warn" : "")}
              style={{ width: `${budget.pct}%` }}
            />
          </div>
          {budget.nativeBytes > 0 ? (
            <div class="muted small">
              Combined with native files: {formatBytes(budget.combinedBytes)} (~{budget.combinedTokens.toLocaleString()} tokens)
            </div>
          ) : null}
          {budget.note ? <div class="small atlas-warn-line">{warnLine(budget.note)}</div> : null}
          {previewHarness === "codex" ? (
            <div class="muted small">Not delivered to plain Codex tabs (applies to Deckhand-managed Codex tabs and --resume).</div>
          ) : null}
        </div>

        {activeH.effective_text ? (
          <pre class="atlas-mem-body">{activeH.effective_text}</pre>
        ) : (
          <p class="muted small">No Deckhand instructions active for {harnessLabel(previewHarness)} yet.</p>
        )}

        {activeH.native_files.length > 0 ? (
          <div class="atlas-prop-details">
            <div class="muted small">Discovered native instruction files ({harnessLabel(previewHarness)}):</div>
            <div class="atlas-list">
              {activeH.native_files.map((nf) => (
                <div key={`${nf.source_path}:${nf.account}`} class="atlas-subrow">
                  <div class="atlas-card-row">
                    <strong class="small">{nf.filename}</strong>
                    <span class="atlas-tag">{nf.account}</span>
                    {nf.has_symlink_ancestor ? <span class="atlas-tag">Symlink</span> : null}
                    {activeH.duplicate_warning && nf.bytes > 0 ? <span class="atlas-tag warn">Duplicate</span> : null}
                    {nf.read_only ? <span class="atlas-tag">Read-only</span> : null}
                    <span class="spacer" />
                    <span class="muted small">{formatBytes(nf.bytes)}</span>
                  </div>
                  <div class="muted small mono atlas-path-line">{nf.source_path}</div>
                  {nf.linked_paths && nf.linked_paths.length > 0 ? (
                    <div class="muted small">
                      +{nf.linked_paths.length} {nf.linked_paths.length === 1 ? "symlink" : "symlinks"}
                    </div>
                  ) : null}
                </div>
              ))}
            </div>
          </div>
        ) : null}
      </div>
    </div>
  );
}
