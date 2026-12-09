// Atlas › Instructions & Skills (instructions_get, subagent_profiles_get, skills_inventory, policy_list).

import { useEffect, useRef, useState } from "preact/hooks";
import { useApp } from "../ctx.ts";
import {
  computeContextBudget,
  effectiveLayersForHarness,
  filterSkills,
  formatBytes,
  harnessLabel,
  harnessOverrideFilename,
  harnessShortLabel,
  overrideModeLabel,
  parseInstructionsData,
  parseSkillsInventory,
  parseSubagentProfiles,
  skillOriginLabel,
  skillStatusLabel,
  SUPPORTED_HARNESSES,
  type InstructionsData,
  type SkillFilter,
  type SkillsInventoryData,
  type SubagentProfilesData,
  type SupportedHarness,
} from "../atlas_customization.ts";
import {
  type PolicyItem,
  type PolicyListData,
  baseName,
  scopeLabel,
  policyTitle,
  policyWhatChanges,
  warnLine,
} from "./shared.ts";

export function AtlasInstructionsPanel({ phone }: { phone?: boolean }) {
  const app = useApp();
  const [instructions, setInstructions] = useState<InstructionsData | null>(null);
  const [subagentProfiles, setSubagentProfiles] = useState<SubagentProfilesData | null>(null);
  const [previewProfileRole, setPreviewProfileRole] = useState<string | null>(null);
  const [skillsInv, setSkillsInv] = useState<SkillsInventoryData>({ deckhand_skills: [], native_skills: [] });
  const [custLoading, setCustLoading] = useState(false);
  const [custMsg, setCustMsg] = useState("");
  const [previewHarness, setPreviewHarness] = useState<SupportedHarness>("pi");
  const [skillFilter, setSkillFilter] = useState<SkillFilter>("all");
  const [skillQuery, setSkillQuery] = useState("");
  const [policies, setPolicies] = useState<PolicyItem[]>([]);
  const [polMsg, setPolMsg] = useState("");
  const custSeqRef = useRef(0);

  const loadInstructionsAndSkills = async () => {
    const seq = ++custSeqRef.current;
    setCustLoading(true);
    const [ir, spr, sr, pr] = await Promise.all([
      app.run({ type: "instructions_get" }),
      app.run({ type: "subagent_profiles_get" }),
      app.run({ type: "skills_inventory" }),
      app.run({ type: "policy_list" }),
    ]);
    if (seq !== custSeqRef.current) return;
    setCustLoading(false);

    const errs: string[] = [];
    if (!ir.ok) {
      errs.push(ir.error || "Could not load instructions");
    } else {
      setInstructions(parseInstructionsData(ir.data));
    }

    if (!spr.ok) {
      errs.push(spr.error || "Could not load subagent profiles");
    } else {
      setSubagentProfiles(parseSubagentProfiles(spr.data));
    }

    if (!sr.ok) {
      errs.push(sr.error || "Could not load skills inventory");
    } else {
      setSkillsInv(parseSkillsInventory(sr.data));
    }
    setCustMsg(errs.join(" · "));

    if (!pr.ok) {
      setPolMsg(pr.error || "Could not load runtime policies");
    } else {
      const data = (pr.data || {}) as PolicyListData;
      setPolicies(Array.isArray(data.policies) ? data.policies : []);
      setPolMsg("");
    }
  };

  useEffect(() => {
    void loadInstructionsAndSkills();
  }, []);

  return (
          <div class="atlas-panel-scroll">
            <div class="atlas-panel-bar">
              <h3>Instructions &amp; Skills</h3>
              <span class="spacer" />
              <button type="button" class="btn small" disabled={custLoading} onClick={() => void loadInstructionsAndSkills()}>
                {custLoading ? "Loading…" : "Refresh"}
              </button>
            </div>
            <p class="muted small">
              {phone
                ? "Read-only on phone — editing instructions and adopting native files require Deckhand on your Mac (click Take Back there while this phone holds the view)."
                : "Editing instructions and adopting native files require your Mac (local confirmation)."}
            </p>
            {custMsg ? <p class="muted small">{custMsg}</p> : null}

            {/* ---- Instructions Section ---- */}
            <div class="atlas-panel-bar">
              <h3>Instructions</h3>
            </div>
            {instructions ? (
              (() => {
                const g = instructions.global;
                const activeH = instructions.harnesses[previewHarness];
                const budget = computeContextBudget(instructions, previewHarness);
                const layers = effectiveLayersForHarness(instructions, previewHarness);
                return (
                  <>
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

                    {subagentProfiles ? (
                      <div class="atlas-card">
                        <div class="atlas-card-row">
                          <strong class="atlas-card-title">Subagent Profiles</strong>
                          <span class="atlas-tag">5 Harnesses</span>
                          <span class="spacer" />
                          <span class="muted small">Create, edit &amp; adopt on your Mac</span>
                        </div>
                        <p class="muted small">
                          Single-file Markdown profiles with YAML frontmatter under <span class="mono">instructions/agents/</span> and <span class="mono">.deckhand/agents/</span>.
                        </p>
                        <div class="atlas-kv-list">
                          {subagentProfiles.profiles.map((p) => {
                            const pKey = p.scope_kind === "project" ? `project:${p.project_path}:${p.role}` : p.role;
                            const open = previewProfileRole === pKey;
                            const projBase = p.project_path ? p.project_path.split("/").pop() || p.project_path : "";
                            const harnessSummary = p.harnesses.length === 0 ? "All" : p.harnesses.map(harnessShortLabel).join(", ");
                            return (
                              <div key={pKey} class="atlas-kv atlas-kv-wrap">
                                <div class="atlas-card-row">
                                  <strong>{p.title || p.role}</strong>
                                  {p.scope_kind === "project" && projBase ? (
                                    <span class="atlas-tag">Project: {projBase}</span>
                                  ) : !p.is_builtin ? (
                                    <span class="atlas-tag">Custom</span>
                                  ) : null}
                                  <span class="atlas-tag">{p.customized ? "Customized" : "Default"}</span>
                                  <span class="spacer" />
                                  <span class="muted small">
                                    {p.lines.toLocaleString()} {p.lines === 1 ? "line" : "lines"} · {formatBytes(p.bytes)} · ~{p.estimated_tokens.toLocaleString()} tok
                                  </span>
                                </div>
                                <div class="atlas-card-row">
                                  <span class="atlas-tag">{p.read_only ? "Read-only" : "Writer"}</span>
                                  <span class="atlas-tag">Model: {p.model || "Inherit"}</span>
                                  <span class="atlas-tag">Think: {p.thinking || "default"}</span>
                                  <span class="atlas-tag">Cross-provider: {p.cross_provider ? "On" : "Off"}</span>
                                  <span class="atlas-tag">Harnesses: {harnessSummary}</span>
                                </div>
                                {p.skills.length > 0 || p.mcp_servers.length > 0 ? (
                                  <div class="muted small">
                                    Skills: {p.skills.length > 0 ? p.skills.join(", ") : "none"} · MCP: {p.mcp_servers.length > 0 ? p.mcp_servers.join(", ") : "all"}
                                  </div>
                                ) : null}
                                {p.shadowed_by.length > 0 ? (
                                  <div class="small atlas-warn-line">
                                    {p.shadowed_by.map((sh) =>
                                      sh.pi_native_wins
                                        ? `Shadowed in pi by ${sh.source_path}`
                                        : `Collides with native ${harnessShortLabel(sh.harness)}: ${sh.source_path}`,
                                    ).join(" · ")}
                                  </div>
                                ) : null}
                                <div class="atlas-card-row">
                                  {p.path ? <span class="muted small mono atlas-path-line">{p.path}</span> : null}
                                  <span class="spacer" />
                                  <button
                                    type="button"
                                    class="btn small"
                                    onClick={() => setPreviewProfileRole(open ? null : pKey)}
                                  >
                                    {open ? "Hide" : "Preview"}
                                  </button>
                                </div>
                                {open ? <pre class="atlas-mem-body">{p.text}</pre> : null}
                              </div>
                            );
                          })}
                        </div>
                        {subagentProfiles.custom_files.length > 0 ? (
                          <div class="atlas-kv-list">
                            <div class="atlas-card-row">
                              <strong class="small">Discovered Native Agents</strong>
                              <span class="atlas-tag">{subagentProfiles.custom_files.length}</span>
                              <span class="spacer" />
                              <span class="muted small">Adopt on your Mac</span>
                            </div>
                            {subagentProfiles.custom_files.map((cf) => {
                              const cfProj = cf.project_path ? cf.project_path.split("/").pop() || cf.project_path : "";
                              return (
                                <div key={`${cf.harness}:${cf.path}`} class="atlas-kv atlas-kv-wrap">
                                  <div class="atlas-card-row">
                                    <span class="atlas-tag">{harnessShortLabel(cf.harness)}</span>
                                    <span class="atlas-tag">{cf.scope_kind === "project" && cfProj ? cfProj : "Global"}</span>
                                    {cf.format === "toml" ? <span class="atlas-tag">TOML</span> : null}
                                    <span>{cf.name}</span>
                                    {cf.shadows.length > 0 ? <span class="atlas-tag warn">Collision</span> : null}
                                    {!cf.can_archive ? <span class="atlas-tag">Read-only</span> : null}
                                    {cf.already_in_deckhand ? <span class="atlas-tag">In Deckhand</span> : null}
                                    <span class="spacer" />
                                    <span class="muted small">
                                      {cf.lines.toLocaleString()} {cf.lines === 1 ? "line" : "lines"} · {formatBytes(cf.bytes)} · ~{cf.estimated_tokens.toLocaleString()} tok
                                    </span>
                                  </div>
                                  <div class="muted small mono atlas-path-line">{cf.path}</div>
                                </div>
                              );
                            })}
                          </div>
                        ) : null}
                      </div>
                    ) : null}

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
                  </>
                );
              })()
            ) : !custLoading ? (
              <p class="muted small">Instructions data is not available yet.</p>
            ) : null}

            {/* ---- Unified Skills Section ---- */}
            {(() => {
              const shadowedCount = skillsInv.deckhand_skills.filter((s) => s.shadowed_by.length > 0).length;
              const filtered = filterSkills(skillsInv, skillFilter, skillQuery);
              const totalShown = filtered.deckhand.length + filtered.native.length;
              return (
                <>
                  <div class="atlas-panel-bar">
                    <h3>Unified Skills</h3>
                    <span class="atlas-tag">{skillsInv.deckhand_skills.length} Deckhand</span>
                    <span class="atlas-tag">{skillsInv.native_skills.length} Native</span>
                    {shadowedCount > 0 ? <span class="atlas-tag warn">{shadowedCount} Shadowed</span> : null}
                  </div>

                  <div class="atlas-skills-controls">
                    <div class="segmented" role="group" aria-label="Skill filter">
                      {(
                        [
                          ["all", "All"],
                          ["deckhand", "Deckhand"],
                          ["native", "Native"],
                          ["atlas", "Atlas learned"],
                          ["shadowed", "Shadowed"],
                        ] as const
                      ).map(([f, lbl]) => (
                        <button key={f} type="button" class={skillFilter === f ? "on" : ""} onClick={() => setSkillFilter(f)}>
                          {lbl}
                        </button>
                      ))}
                    </div>
                    <input
                      type="search"
                      class="atlas-search-input"
                      placeholder="Filter skills…"
                      value={skillQuery}
                      onInput={(e) => setSkillQuery((e.target as HTMLInputElement).value)}
                    />
                  </div>

                  {totalShown === 0 && !custLoading ? (
                    <p class="muted small">
                      {skillsInv.deckhand_skills.length === 0 && skillsInv.native_skills.length === 0
                        ? "No Deckhand or native skills found yet."
                        : "No skills match the current filter."}
                    </p>
                  ) : (
                    <div class="atlas-list">
                      {filtered.deckhand.map((sk) => {
                        const isShadowed = sk.shadowed_by.length > 0;
                        const piNativeWins = sk.shadowed_by.some((sh) => sh.pi_native_wins);
                        const scopeProjectsLabel = sk.scope_projects.length > 0
                          ? `Only: ${sk.scope_projects.map(baseName).join(", ")}`
                          : "Global";
                        return (
                          <div key={`dh:${sk.name}`} class={"atlas-card" + (isShadowed || sk.assets.dirty ? " warn" : "")}>
                            <div class="atlas-card-row">
                              <strong class="atlas-card-title">{sk.name}</strong>
                              <span class="atlas-tag">{skillOriginLabel(sk.created_by)}</span>
                              <span class={"atlas-tag" + (sk.status === "stale" ? " warn" : "")}>{skillStatusLabel(sk.status)}</span>
                              {sk.pinned ? <span class="atlas-tag">Pinned</span> : null}
                              {sk.locked ? <span class="atlas-tag">Locked</span> : null}
                              {sk.assets.has_assets ? (
                                <span class="atlas-tag">
                                  {sk.assets.file_count} {sk.assets.file_count === 1 ? "file" : "files"}
                                </span>
                              ) : null}
                              {sk.assets.dirty ? <span class="atlas-tag warn">Needs sync on Mac</span> : null}
                              <span class="spacer" />
                              <span class="muted small">
                                {sk.usage_count} {sk.usage_count === 1 ? "use" : "uses"}
                              </span>
                            </div>
                            {sk.description ? <div class="small">{sk.description}</div> : null}
                            <div class="atlas-card-row">
                              {sk.scope_harnesses.length === 0 ? (
                                <span class="atlas-tag">All harnesses</span>
                              ) : (
                                sk.scope_harnesses.map((h) => (
                                  <span key={h} class="atlas-tag">
                                    {harnessShortLabel(h)}
                                  </span>
                                ))
                              )}
                              <span class="muted small">{scopeProjectsLabel}</span>
                            </div>
                            {isShadowed ? (
                              <div class="atlas-shadow-banner">
                                <div class="small atlas-warn-line">
                                  {piNativeWins
                                    ? warnLine("Shadowed in pi (native wins) — pi loads native skills first, so this Deckhand skill is overridden. Archive the native copy or rename on your Mac.")
                                    : warnLine("Shadowed by a native skill with the same name.")}
                                </div>
                                {sk.shadowed_by.map((sh) => (
                                  <div key={`${sh.harness}:${sh.account}:${sh.source_path}`} class="muted small mono atlas-path-line">
                                    {harnessShortLabel(sh.harness)} ({sh.account}): {sh.source_path}
                                  </div>
                                ))}
                              </div>
                            ) : null}
                          </div>
                        );
                      })}

                      {filtered.native.map((ns) => (
                        <div key={`native:${ns.harness}:${ns.account}:${ns.source_path}`} class="atlas-card">
                          <div class="atlas-card-row">
                            <strong class="atlas-card-title">{ns.name}</strong>
                            <span class="atlas-tag">
                              Native · {harnessShortLabel(ns.harness)} ({ns.account})
                            </span>
                            {ns.file_count > 0 ? (
                              <span class="atlas-tag">
                                {ns.file_count} {ns.file_count === 1 ? "file" : "files"}
                              </span>
                            ) : null}
                            {ns.is_symlink || ns.has_symlink_ancestor ? <span class="atlas-tag">Symlink</span> : null}
                            {ns.already_in_deckhand ? <span class="atlas-tag warn">Already in Deckhand</span> : null}
                            <span class="spacer" />
                            <span class="muted small">Adopt on your Mac</span>
                          </div>
                          {ns.description ? <div class="small">{ns.description}</div> : null}
                          <div class="muted small mono atlas-path-line">{ns.source_path}</div>
                          {ns.linked_paths && ns.linked_paths.length > 0 ? (
                            <div class="muted small">
                              +{ns.linked_paths.length} {ns.linked_paths.length === 1 ? "symlink" : "symlinks"}
                            </div>
                          ) : null}
                        </div>
                      ))}
                    </div>
                  )}
                </>
              );
            })()}

            {/* ---- Runtime Policies & Guardrails Section ---- */}
            <div class="atlas-panel-bar">
              <h3>Runtime Policies &amp; Guardrails (pi only)</h3>
            </div>
            <p class="muted small">Runtime policies watch pi tabs for error or retry loops with no extra model calls. Turning policies on or off requires approval at your Mac.</p>
            {polMsg ? <p class="muted small">{polMsg}</p> : null}
            {policies.length === 0 && !custLoading ? (
              <p class="muted small">No pi runtime policies active yet.</p>
            ) : (
              <div class="atlas-list">
                {policies.map((p) => (
                  <div key={p.id} class="atlas-card">
                    <div class="atlas-card-row">
                      <span class="atlas-tag">Runtime policy (pi only)</span>
                      <strong class="atlas-card-title">{policyTitle(p.kind)}</strong>
                      <span class="atlas-tag">{p.enabled ? "On" : "Off"}</span>
                      <span class="spacer" />
                      <span class="muted small">
                        After {p.threshold}× · cap {p.max_triggers_per_session}/tab
                      </span>
                    </div>
                    <div class="muted small">Applies to: {scopeLabel(p.scope_projects, "pi", p.scope_models, true)}</div>
                    <div class="small">{policyWhatChanges(p.kind, p.threshold)}</div>
                  </div>
                ))}
              </div>
            )}
          </div>
  );
}
