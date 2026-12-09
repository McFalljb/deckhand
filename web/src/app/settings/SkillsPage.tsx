// Settings › Skills in a browser (the window's src/ui_settings_skills.odin), read-only, as a
// master-detail (MasterDetail.tsx): skills_inventory and adoption_list are a browser's to read;
// adopting, trusting, scoping, deleting (archiving), restoring and deleting for good are this Mac's
// user's (.User_Here), so the detail shows them greyed with "At your Mac". The Archived filter
// lists archived Deckhand skills and the skills removed into adoption-backups/ (Deckhand or
// native) that were not restored.

import { useEffect, useRef, useState } from "preact/hooks";
import { useApp } from "../ctx.ts";
import {
  filterSkills,
  formatBytes,
  harnessShortLabel,
  parseAdoptionList,
  parseSkillsInventory,
  removedSkills,
  SKILL_FILTERS,
  skillCreatedBy,
  skillOriginLabel,
  skillStatusLabel,
  type AdoptionItem,
  type DeckhandSkillItem,
  type NativeSkillItem,
  type SkillFilter,
  type SkillsInventoryData,
} from "../atlas_customization.ts";
import { baseName, warnLine } from "../atlas/shared.ts";
import { RefreshBar } from "./RefreshBar.tsx";
import { dayLabel, Facts, MacActions, MasterDetail, mdCurrent, type MdDetail, type MdRow } from "./MasterDetail.tsx";

const natKey = (ns: NativeSkillItem) => `nat:${ns.harness}:${ns.account}:${ns.source_path}`;
const harnessList = (hs: string[]) => (hs.length ? hs.map(harnessShortLabel).join(", ") : "All harnesses");
// "All projects" for none (the window's sp_skill_projects), else their names (and how many more).
const projectList = (ps: string[], other = 0) => (ps.length || other ? ps.map(baseName).join(", ") + (other ? ` (+${other} more)` : "") : "All projects");
const removedOrigin = (a: AdoptionItem) => (a.kind === "native_skill_removed" ? "Native" : "Deckhand");

function deckhandDetail(sk: DeckhandSkillItem): MdDetail {
  const archived = sk.status === "archived";
  const piNativeWins = sk.shadowed_by.some((sh) => sh.pi_native_wins);
  return {
    title: sk.name,
    badges: [skillStatusLabel(sk.status), skillOriginLabel(sk.created_by), sk.locked ? "Locked" : "", sk.scope_invalid ? { text: "Scope unreadable", warn: true } : "", sk.pinned ? "Pinned" : "", sk.version ? `v${sk.version}` : ""],
    actions: <MacActions labels={archived ? ["Restore", "Delete permanently…"] : sk.assets.dirty ? ["Sync updated files", "Delete…"] : ["Delete…"]} />,
    body: (
      <>
        {sk.description ? <p class="small">{sk.description}</p> : null}
        {archived ? <p class="muted small">Archived: agents don't load it. Restore it or delete it permanently at your Mac.</p> : null}
        {sk.assets.dirty && !archived ? <p class="small atlas-warn-line">{warnLine("Its files changed since they were last synced to your harnesses: Sync updated files.")}</p> : null}
        {sk.scope_invalid ? <p class="small atlas-warn-line">{warnLine("Its scope can't be read: fix it at your Mac.")}</p> : null}
        {sk.shadowed_by.length ? (
          <div class="atlas-shadow-banner">
            <div class="small atlas-warn-line">
              {piNativeWins
                ? warnLine("Shadowed in pi (native wins): pi loads native skills first, so this Deckhand skill is overridden. Archive the native copy or rename it at your Mac.")
                : warnLine("Shadowed by a native skill with the same name.")}
            </div>
            {sk.shadowed_by.map((sh) => (
              <div class="muted small mono atlas-path-line">
                {harnessShortLabel(sh.harness)} ({sh.account}): {sh.source_path}
              </div>
            ))}
          </div>
        ) : null}
        <Facts
          rows={[
            ["Created by", skillCreatedBy(sk.created_by)],
            ["Status", skillStatusLabel(sk.status)],
            ["Version", sk.version ? `v${sk.version}` : ""],
            ["Uses", `${sk.usage_count} ${sk.usage_count === 1 ? "use" : "uses"}`],
            ["Last used", sk.last_used_ts ? dayLabel(sk.last_used_ts) : "Never"],
            ["Harnesses", harnessList(sk.scope_harnesses)],
            ["Projects", projectList(sk.scope_projects, sk.scope_projects_other)],
            ["Models", sk.scope_models.length ? sk.scope_models.join(", ") : "All models"],
            ["Locked", sk.locked ? "Yes: Atlas can't change it" : "No"],
            ["Pinned", sk.pinned ? "Yes: it never goes stale" : "No"],
            ["Atlas patches", sk.allow_atlas_patches ? "Allowed" : "Not allowed"],
            ["Files", sk.assets.has_assets ? `${sk.assets.file_count} ${sk.assets.file_count === 1 ? "file" : "files"} · ${formatBytes(sk.assets.total_bytes)}${sk.assets.trusted ? " · trusted" : " · not trusted"}` : ""],
            ["Needs sync", sk.assets.dirty && !archived ? "Yes: its files changed since the last sync" : ""],
            ["Evidence", sk.evidence],
            ["Path", sk.path ? <span class="mono">{sk.path}</span> : ""],
          ]}
        />
      </>
    ),
  };
}

function nativeDetail(ns: NativeSkillItem): MdDetail {
  return {
    title: ns.name,
    badges: [`Native · ${harnessShortLabel(ns.harness)} (${ns.account})`, ns.is_symlink || ns.has_symlink_ancestor ? "Link" : "", ns.already_in_deckhand ? { text: "Already in Deckhand", warn: true } : ""],
    actions: <MacActions labels={ns.can_remove ? ["Adopt…", "Delete…"] : ["Adopt…"]} />,
    body: (
      <>
        {ns.description ? <p class="small">{ns.description}</p> : null}
        <Facts
          rows={[
            ["Harness", harnessShortLabel(ns.harness) + (ns.also_codex ? " (Codex reads it too)" : "")],
            ["Account", ns.account],
            ["Files", ns.file_count ? `${ns.file_count} ${ns.file_count === 1 ? "file" : "files"}` : ""],
            ["Path", <span class="mono">{ns.source_path}</span>],
            ["Links", ns.linked_paths.length ? <span class="mono">{ns.linked_paths.join("\n")}</span> : ""],
          ]}
        />
      </>
    ),
  };
}

function removedDetail(a: AdoptionItem): MdDetail {
  return {
    title: baseName(a.source_path) || a.id,
    badges: [removedOrigin(a), `Removed ${dayLabel(a.ts)}`],
    actions: <MacActions labels={["Restore", "Delete permanently…"]} />,
    body: (
      <>
        <p class="muted small">Removed from its folder and kept in Deckhand's backups until you delete it permanently.</p>
        <Facts
          rows={[
            ["Origin", removedOrigin(a) + (a.kind === "native_skill_removed" ? ` · ${harnessShortLabel(a.harness)} (${a.account})` : "")],
            ["Removed", dayLabel(a.ts)],
            ["Was at", <span class="mono">{a.source_path}</span>],
            ["Backup", <span class="mono">{a.id}</span>],
          ]}
        />
      </>
    ),
  };
}

export function SkillsPage() {
  const app = useApp();
  const [skillsInv, setSkillsInv] = useState<SkillsInventoryData>({ deckhand_skills: [], native_skills: [] });
  const [removed, setRemoved] = useState<AdoptionItem[]>([]);
  const [skillFilter, setSkillFilter] = useState<SkillFilter>("all");
  const [skillQuery, setSkillQuery] = useState("");
  const [chosen, setChosen] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const [err, setErr] = useState("");
  const seq = useRef(0);
  const load = async () => {
    const n = ++seq.current;
    setLoading(true);
    const r = await app.link.run({ type: "skills_inventory" });
    const ar = await app.link.run({ type: "adoption_list" });
    if (n !== seq.current) return;
    setLoading(false);
    // the removed skills are an extra: a failed read leaves the list as it was
    if (ar.ok) setRemoved(removedSkills(parseAdoptionList(ar.data)));
    if (!r.ok) return setErr(r.error || "Could not load skills inventory");
    setErr("");
    setSkillsInv(parseSkillsInventory(r.data));
  };
  useEffect(() => {
    void load();
  }, []);

  const q = skillQuery.trim().toLowerCase();
  const filtered = filterSkills(skillsInv, skillFilter, skillQuery);
  const gone = skillFilter === "archived" ? removed.filter((a) => !q || a.source_path.toLowerCase().includes(q)) : [];
  const shadowedCount = skillsInv.deckhand_skills.filter((s) => s.status !== "archived" && s.shadowed_by.length > 0).length;
  const archivedCount = skillsInv.deckhand_skills.filter((s) => s.status === "archived").length + removed.length;

  const rows: MdRow[] = [
    ...filtered.deckhand.map((sk) => ({
      id: `dh:${sk.name}`,
      title: sk.name,
      group: skillFilter === "archived" ? "Archived" : "Deckhand skills",
      dim: sk.status === "archived",
      badges: [
        sk.status === "active" ? "" : { text: skillStatusLabel(sk.status), warn: sk.status === "stale" },
        sk.created_by === "agent" ? "Atlas learned" : "",
        sk.locked ? "Locked" : "",
        sk.shadowed_by.length && sk.status !== "archived" ? { text: "Shadowed", warn: true } : "",
        sk.assets.dirty && sk.status !== "archived" ? { text: "Needs sync", warn: true } : "",
        sk.scope_invalid ? { text: "Scope unreadable", warn: true } : "",
      ],
      sub: `${sk.usage_count} ${sk.usage_count === 1 ? "use" : "uses"}${sk.last_used_ts ? ` · last ${dayLabel(sk.last_used_ts)}` : ""} · ${harnessList(sk.scope_harnesses)}${sk.scope_projects.length ? ` · Only: ${projectList(sk.scope_projects)}` : ""}`,
    })),
    ...gone.map((a) => ({
      id: `rm:${a.id}`,
      title: baseName(a.source_path) || a.id,
      group: "Removed",
      dim: true,
      badges: [removedOrigin(a), `Removed ${dayLabel(a.ts)}`],
      sub: a.source_path,
    })),
    ...filtered.native.map((ns) => ({
      id: natKey(ns),
      title: ns.name,
      group: "Native skills",
      badges: [`Native · ${harnessShortLabel(ns.harness)}`, ns.already_in_deckhand ? { text: "Already in Deckhand", warn: true } : "", ns.is_symlink ? "Link" : ""],
      sub: ns.description || ns.source_path,
    })),
  ];
  const current = mdCurrent(rows, chosen, app.phone);
  let detail: MdDetail | null = null;
  if (current?.startsWith("dh:")) {
    const sk = skillsInv.deckhand_skills.find((s) => `dh:${s.name}` === current);
    if (sk) detail = deckhandDetail(sk);
  } else if (current?.startsWith("rm:")) {
    const a = removed.find((x) => `rm:${x.id}` === current);
    if (a) detail = removedDetail(a);
  } else if (current) {
    const ns = skillsInv.native_skills.find((s) => natKey(s) === current);
    if (ns) detail = nativeDetail(ns);
  }
  const nothing = skillsInv.deckhand_skills.length === 0 && skillsInv.native_skills.length === 0 && removed.length === 0;

  return (
    <div class="set-md-page set-readonly">
      <RefreshBar loading={loading} err={err} load={load} />
      <div class="atlas-panel-bar">
        <h3>Unified Skills</h3>
        <span class="atlas-tag">{skillsInv.deckhand_skills.length - skillsInv.deckhand_skills.filter((s) => s.status === "archived").length} Deckhand</span>
        <span class="atlas-tag">{skillsInv.native_skills.length} Native</span>
        {shadowedCount > 0 ? <span class="atlas-tag warn">{shadowedCount} Shadowed</span> : null}
        {archivedCount > 0 ? <span class="atlas-tag">{archivedCount} Archived</span> : null}
      </div>
      <MasterDetail
        name="Skills"
        head={
          <>
            <div class="set-md-chips" role="group" aria-label="Skill filter">
              {SKILL_FILTERS.map(([f, lbl]) => (
                <button type="button" aria-pressed={skillFilter === f ? "true" : "false"} class={"set-md-chip" + (skillFilter === f ? " on" : "")} onClick={() => setSkillFilter(f)}>
                  {lbl}
                </button>
              ))}
            </div>
            <input type="search" class="atlas-search-input set-md-search" placeholder="Filter skills…" value={skillQuery} onInput={(e) => setSkillQuery((e.target as HTMLInputElement).value)} />
          </>
        }
        rows={rows}
        current={current}
        onSelect={setChosen}
        detail={detail}
        empty={loading ? "Loading…" : nothing ? "No Deckhand or native skills found yet." : skillFilter === "archived" ? "No archived skills." : "No matching skills."}
        placeholder="Select a skill to see its details."
      />
    </div>
  );
}
