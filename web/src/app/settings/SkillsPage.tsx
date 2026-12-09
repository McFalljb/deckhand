// Settings › Skills in a browser (the window's src/ui_settings_skills.odin), read-only:
// skills_inventory is a browser's to read; adopting, trusting and scoping skills are refused to a
// browser (WEB_REFUSED), and the rest of a skill's governance is at the Mac.

import { useEffect, useRef, useState } from "preact/hooks";
import { useApp } from "../ctx.ts";
import {
  filterSkills,
  harnessShortLabel,
  parseSkillsInventory,
  skillOriginLabel,
  skillStatusLabel,
  type SkillFilter,
  type SkillsInventoryData,
} from "../atlas_customization.ts";
import { baseName, warnLine } from "../atlas/shared.ts";
import { RefreshBar } from "./RefreshBar.tsx";

export function SkillsPage() {
  const app = useApp();
  const [skillsInv, setSkillsInv] = useState<SkillsInventoryData>({ deckhand_skills: [], native_skills: [] });
  const [skillFilter, setSkillFilter] = useState<SkillFilter>("all");
  const [skillQuery, setSkillQuery] = useState("");
  const [loading, setLoading] = useState(false);
  const [err, setErr] = useState("");
  const seq = useRef(0);
  const load = async () => {
    const n = ++seq.current;
    setLoading(true);
    const r = await app.link.run({ type: "skills_inventory" });
    if (n !== seq.current) return;
    setLoading(false);
    if (!r.ok) return setErr(r.error || "Could not load skills inventory");
    setErr("");
    setSkillsInv(parseSkillsInventory(r.data));
  };
  useEffect(() => {
    void load();
  }, []);
  return (
    <div class="atlas-panel-scroll set-readonly">
      <RefreshBar loading={loading} err={err} load={load} />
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
                  <button key={f} type="button" aria-pressed={skillFilter === f ? "true" : "false"} class={skillFilter === f ? "on" : ""} onClick={() => setSkillFilter(f)}>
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

            {totalShown === 0 && !loading ? (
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
    </div>
  );
}
