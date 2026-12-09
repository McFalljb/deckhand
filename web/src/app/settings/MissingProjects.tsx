// Settings › Sessions, Folders & Safety › Folders: "Missing project folders: N · Remove…" (hidden
// at 0), with its confirmation in the row. Remove sends projects_forget_missing {cwds} (a browser
// may) with the folders the confirmation counted, and only those (not one gone since): Deckhand drops the list entries of this Mac's projects whose folder is gone, and keeps their
// session history; a project whose folder comes back is listed again. N counts what the core
// removes as far as the state shows it: projects on this Mac (machine 0) marked `missing`, not
// pinned, without an open session. The result is the core's reply (`removed`), never assumed.

import { useState } from "preact/hooks";
import { useApp } from "../ctx.ts";
import type { Store } from "../../state.ts";

// The folders Remove takes out of the list: this Mac's projects marked missing, not pinned, not open.
export function missingProjectCwds(store: Store): string[] {
  const pinned = new Set<string>(store.sidebar.pinned_projects ?? []);
  const open = store.openSessions;
  return store.projects.filter((p) => !p.machine && p.missing && !pinned.has(p.cwd) && !open.some((s) => s.project_id === p.id || s.cwd === p.cwd)).map((p) => p.cwd);
}

export function missingProjectCount(store: Store): number {
  return missingProjectCwds(store).length;
}

export function MissingProjectsRow() {
  const app = useApp();
  const [asking, setAsking] = useState(false);
  const [busy, setBusy] = useState(false);
  const cwds = missingProjectCwds(app.store);
  const n = cwds.length;
  if (n === 0) return null;
  const projects = n === 1 ? "project" : "projects";
  const remove = async () => {
    setBusy(true);
    const r = await app.link.run({ type: "projects_forget_missing", cwds }); // the ones counted, no more
    setBusy(false);
    setAsking(false);
    if (!r.ok) return app.toast(r.error || "Could not remove the missing projects", true);
    const removed = Math.max(0, Math.floor(Number((r.data as any)?.removed) || 0));
    app.toast(removed ? `Removed ${removed} missing ${removed === 1 ? "project" : "projects"} from Deckhand's list` : "No missing projects could be removed (pinned, open or busy ones stay)");
  };
  return (
    <div class={"set-row missing-projects" + (asking ? " stack" : "")} data-row="missing-projects">
      <div class="set-text">
        <div class="set-label">
          Missing project folders: {n}
        </div>
        {asking ? (
          <div class="set-hint">
            Remove {n} missing {projects} from Deckhand's list? Their session history stays on disk; a project comes back if its folder does.
          </div>
        ) : (
          <div class="set-hint">Projects whose folder no longer exists</div>
        )}
      </div>
      <div class="set-controls">
        {asking ? (
          <>
            <button type="button" class="btn small danger" disabled={busy} onClick={() => void remove()}>
              {busy ? "Removing…" : `Remove ${n}`}
            </button>
            <button type="button" class="btn small" disabled={busy} onClick={() => setAsking(false)}>
              Cancel
            </button>
          </>
        ) : (
          <button type="button" class="btn small" onClick={() => setAsking(true)}>
            Remove…
          </button>
        )}
      </div>
    </div>
  );
}
