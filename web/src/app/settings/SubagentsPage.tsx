// Settings › Subagents in a browser (the window's src/ui_settings_subagents.odin), read-only:
// subagent_profiles_get is a browser's to read; creating, editing, cloning, deleting and adopting
// profiles are this Mac's user's only.

import { useEffect, useRef, useState } from "preact/hooks";
import { useApp } from "../ctx.ts";
import { formatBytes, harnessShortLabel, parseSubagentProfiles, type SubagentProfilesData } from "../atlas_customization.ts";
import { RefreshBar } from "./RefreshBar.tsx";

export function SubagentsPage() {
  const app = useApp();
  const [subagentProfiles, setSubagentProfiles] = useState<SubagentProfilesData | null>(null);
  const [previewProfileRole, setPreviewProfileRole] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const [err, setErr] = useState("");
  const seq = useRef(0);
  const load = async () => {
    const n = ++seq.current;
    setLoading(true);
    const r = await app.link.run({ type: "subagent_profiles_get" });
    if (n !== seq.current) return;
    setLoading(false);
    if (!r.ok) return setErr(r.error || "Could not load subagent profiles");
    setErr("");
    setSubagentProfiles(parseSubagentProfiles(r.data));
  };
  useEffect(() => {
    void load();
  }, []);
  return (
    <div class="atlas-panel-scroll set-readonly">
      <RefreshBar loading={loading} err={err} load={load} />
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
    </div>
  );
}
