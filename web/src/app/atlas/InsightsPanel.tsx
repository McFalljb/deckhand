// Atlas › Insights & Problems (the window's src/ui_atlas_insights.odin), as a browser may see it:
//   Cases (atlas_cases_list, muted ones in "Muted (N)"): atlas/CasesSection.tsx. A detector
//   Case's "Problem details" is its atlas_problems row (titles, operations and counts; a browser
//   never gets Occurrences). Investigate, Mute, Unmute and opening a Fix Session are at the Mac.
// Loads on opening the tab use link.run (an inline error, no toast); a button's command uses
// app.run, which toasts a failure itself.

import { useEffect } from "preact/hooks";
import { useApp } from "../ctx.ts";
import { CasesSection } from "./CasesSection.tsx";
import { atlasOverview, useAtlasOverview } from "./overview.ts";

export function AtlasInsightsPanel() {
  const app = useApp();
  // the one shared overview read (overview.ts); its error is the pinned strip's when one shows
  const { err, pinned } = useAtlasOverview(app);
  useEffect(() => {
    void atlasOverview(app).load();
  }, []);
  const ovErr = err && !pinned ? err : "";
  return (
    <div class="atlas-panel-scroll">
      {ovErr ? <div class="small atlas-warn-line">{ovErr}</div> : null}
      <CasesSection />
    </div>
  );
}
