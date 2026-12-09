// Settings › Subagents in a browser (the window's src/ui_settings_subagents.odin), read-only, as a
// master-detail (MasterDetail.tsx): subagent_profiles_get is a browser's to read; creating, editing,
// cloning, deleting (archiving), restoring, deleting for good and adopting profiles are this Mac's
// user's (.User_Here), so the detail shows them greyed with "At your Mac". The Archived filter lists
// the reply's `archived` profiles (absent from an older core: none).

import { useEffect, useRef, useState } from "preact/hooks";
import { useApp } from "../ctx.ts";
import {
  formatBytes,
  harnessShortLabel,
  parseSubagentProfiles,
  subagentLintCount,
  type SubagentCustomFileItem,
  type SubagentProfileItem,
  type SubagentProfilesData,
} from "../atlas_customization.ts";
import { baseName } from "../atlas/shared.ts";
import { RefreshBar } from "./RefreshBar.tsx";
import { dayLabel, Facts, MacActions, MasterDetail, mdCurrent, ScrollText, type Badge, type MdDetail, type MdRow } from "./MasterDetail.tsx";

// The window's filter chips (SP_SUB_FILTER_LABELS), and Archived.
type SubFilter = "all" | "builtin" | "global" | "project" | "native" | "archived";
const SUB_FILTERS: [SubFilter, string][] = [
  ["all", "All"],
  ["builtin", "Built-in"],
  ["global", "Global"],
  ["project", "Project"],
  ["native", "Native"],
  ["archived", "Archived"],
];

const profKey = (p: SubagentProfileItem) => (p.scope_kind === "project" ? `project:${p.project_path}:${p.role}` : p.role);
const slugOf = (p: SubagentProfileItem) => p.slug || p.role;
const list = (xs: string[], none: string) => (xs.length ? xs.join(", ") : none);
const size = (lines: number, bytes: number, tokens: number) => `${lines.toLocaleString()} ${lines === 1 ? "line" : "lines"} · ${formatBytes(bytes)} · ~${tokens.toLocaleString()} tok`;

function scopeBadge(p: SubagentProfileItem): Badge {
  if (p.scope_kind === "project") return `Project: ${baseName(p.project_path) || p.project_path}`;
  if (p.is_builtin) return p.customized ? "Customized" : "Default";
  return "Global";
}

function profileDetail(p: SubagentProfileItem, archivedTs = 0): MdDetail {
  const archived = archivedTs > 0;
  const actions = archived ? ["Restore", "Delete permanently…"] : p.is_builtin ? (p.customized ? ["Clone…", "Reset to default…"] : ["Clone…"]) : ["Clone…", "Delete…"];
  return {
    title: slugOf(p),
    subtitle: p.title && p.title !== slugOf(p) ? p.title : "",
    badges: [scopeBadge(p), p.is_builtin ? "Built-in" : "Custom", p.read_only ? "Read-only" : "Writer", p.model, archived ? `Archived ${dayLabel(archivedTs)}` : "", p.shadowed_by.length ? { text: "Shadowed", warn: true } : ""],
    actions: <MacActions labels={actions} />,
    body: (
      <>
        {p.description ? <p class="small">{p.description}</p> : null}
        {archived ? <p class="muted small">Archived: no harness gets it. Restore it or delete it permanently at your Mac.</p> : null}
        {p.shadowed_by.length ? (
          <div class="small atlas-warn-line">
            {p.shadowed_by.map((sh) => (sh.pi_native_wins ? `Shadowed in pi by ${sh.source_path}` : `Collides with native ${harnessShortLabel(sh.harness)}: ${sh.source_path}`)).join(" · ")}
          </div>
        ) : null}
        <Facts
          rows={[
            ["Slug", <span class="mono">{slugOf(p)}</span>],
            ["Title", p.title],
            ["Scope", p.scope_kind === "project" ? `Project: ${p.project_path}` : "Global"],
            ["Mode", p.read_only ? "Read-only" : "Writer"],
            ["Model", p.model || "Inherit"],
            ["Fallback models", p.fallback_models.join(", ")],
            ["Thinking", p.thinking || "Default"],
            ["Cross-provider", p.cross_provider ? "On" : "Off"],
            ["Harnesses", p.harnesses.length ? p.harnesses.map(harnessShortLabel).join(", ") : "All harnesses"],
            ["Projects", p.projects.length ? p.projects.map(baseName).join(", ") : ""],
            ["Skills", list(p.skills, "None")],
            ["MCP", list(p.mcp_servers, "All")],
            ["Tools", p.tools.join(", ")],
            ["Excluded tools", p.exclude_tools.join(", ")],
            ["Runs", p.async ? "In the background" : ""],
            ["Timeout", p.timeout_ms ? `${Math.round(p.timeout_ms / 1000)} s` : ""],
            ["Size", size(p.lines, p.bytes, p.estimated_tokens)],
            ["Path", p.path ? <span class="mono">{p.path}</span> : ""],
          ]}
        />
        {p.text || p.default_text ? <ScrollText label={`${slugOf(p)}.md`} text={p.text || p.default_text} /> : null}
      </>
    ),
  };
}

function nativeDetail(cf: SubagentCustomFileItem): MdDetail {
  return {
    title: cf.name,
    badges: [`Native · ${harnessShortLabel(cf.harness)}`, cf.scope_kind === "project" ? `Project: ${baseName(cf.project_path)}` : "Global", cf.format === "toml" ? "TOML" : "", cf.shadows.length ? { text: "Collision", warn: true } : "", cf.already_in_deckhand ? "In Deckhand" : ""],
    actions: <MacActions labels={["Adopt…"]} />,
    body: (
      <Facts
        rows={[
          ["Harness", `${harnessShortLabel(cf.harness)} (${cf.account})`],
          ["Scope", cf.scope_kind === "project" ? `Project: ${cf.project_path}` : "Global"],
          ["Format", cf.format === "toml" ? "TOML" : "Markdown"],
          ["Writable", cf.can_archive ? "Yes" : "No: read-only"],
          ["Size", size(cf.lines, cf.bytes, cf.estimated_tokens)],
          ["Path", <span class="mono">{cf.path}</span>],
        ]}
      />
    ),
  };
}

export function SubagentsPage() {
  const app = useApp();
  const [data, setData] = useState<SubagentProfilesData | null>(null);
  const [filter, setFilter] = useState<SubFilter>("all");
  const [query, setQuery] = useState("");
  const [chosen, setChosen] = useState<string | null>(null);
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
    setData(parseSubagentProfiles(r.data));
  };
  useEffect(() => {
    void load();
  }, []);

  const q = query.trim().toLowerCase();
  const hit = (...fields: string[]) => !q || fields.some((f) => f.toLowerCase().includes(q));
  const profiles = (data?.profiles ?? []).filter((p) => {
    if (filter === "native" || filter === "archived") return false;
    if (filter === "builtin" && !p.is_builtin) return false;
    if (filter === "global" && p.scope_kind === "project") return false;
    if (filter === "project" && p.scope_kind !== "project") return false;
    return hit(p.role, p.slug, p.title, p.description, p.model);
  });
  const natives = filter === "all" || filter === "native" ? (data?.custom_files ?? []).filter((cf) => hit(cf.name, cf.harness, cf.path, cf.account)) : [];
  const archived = filter === "archived" ? (data?.archived ?? []).filter((p) => hit(p.role, p.slug, p.title, p.description, p.model)) : [];
  // the window's row badges: its scope, then its lint count (or Shadowed)
  const lintOrShadow = (p: SubagentProfileItem): Badge => {
    const n = subagentLintCount(p.text || p.default_text);
    return n ? { text: `${n} lint`, warn: true } : p.shadowed_by.length ? { text: "Shadowed", warn: true } : "";
  };
  const rows: MdRow[] = [
    ...profiles.map((p) => ({
      id: "p:" + profKey(p),
      title: slugOf(p),
      group: "Deckhand profiles",
      badges: [scopeBadge(p), lintOrShadow(p)],
      sub: `${p.read_only ? "read-only" : "writer"} · ${p.model || "Inherit"}`,
    })),
    ...archived.map((p) => ({
      id: "a:" + profKey(p),
      title: slugOf(p),
      group: "Archived",
      dim: true,
      badges: [`Archived ${dayLabel(p.archived_ts)}`],
      sub: `${p.read_only ? "read-only" : "writer"} · ${p.model || "Inherit"}`,
    })),
    ...natives.map((cf) => ({
      id: `n:${cf.harness}:${cf.path}`,
      title: cf.name,
      group: "Discovered native agents",
      badges: [`Native · ${harnessShortLabel(cf.harness)}`],
      sub: cf.path,
    })),
  ];
  const current = mdCurrent(rows, chosen, app.phone);
  let detail: MdDetail | null = null;
  if (current?.startsWith("p:")) {
    const p = data?.profiles.find((x) => "p:" + profKey(x) === current);
    if (p) detail = profileDetail(p);
  } else if (current?.startsWith("a:")) {
    const p = data?.archived.find((x) => "a:" + profKey(x) === current);
    if (p) detail = profileDetail(p, p.archived_ts || 1);
  } else if (current) {
    const cf = data?.custom_files.find((x) => `n:${x.harness}:${x.path}` === current);
    if (cf) detail = nativeDetail(cf);
  }

  return (
    <div class="set-md-page set-readonly">
      <RefreshBar loading={loading} err={err} load={load} />
      <div class="atlas-panel-bar">
        <h3>Subagent Profiles</h3>
        <span class="atlas-tag">{data?.profiles.length ?? 0} Deckhand</span>
        <span class="atlas-tag">{data?.custom_files.length ?? 0} Native</span>
        {data?.archived.length ? <span class="atlas-tag">{data.archived.length} Archived</span> : null}
        <span class="spacer" />
        <span class="muted small">
          Markdown profiles under <span class="mono">instructions/agents/</span> and <span class="mono">.deckhand/agents/</span>
        </span>
      </div>
      <MasterDetail
        name="Subagents"
        head={
          <>
            <div class="set-md-chips" role="group" aria-label="Subagent filter">
              {SUB_FILTERS.map(([f, lbl]) => (
                <button type="button" aria-pressed={filter === f ? "true" : "false"} class={"set-md-chip" + (filter === f ? " on" : "")} onClick={() => setFilter(f)}>
                  {f === "archived" && data?.archived.length ? `${lbl} (${data.archived.length})` : lbl}
                </button>
              ))}
            </div>
            <input type="search" class="atlas-search-input set-md-search" placeholder="Filter subagents…" value={query} onInput={(e) => setQuery((e.target as HTMLInputElement).value)} />
          </>
        }
        rows={rows}
        current={current}
        onSelect={setChosen}
        detail={detail}
        empty={loading && !data ? "Loading…" : filter === "archived" ? "No archived subagents." : "No matching subagents."}
        placeholder="Select a subagent to see its details."
      />
    </div>
  );
}
