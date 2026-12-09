// The read-only Settings pages' top line: Refresh, and what went wrong (or an empty note).

export function RefreshBar({ loading, err, load, empty }: { loading: boolean; err: string; load: () => void; empty?: string }) {
  return (
    <>
      <div class="atlas-panel-bar">
        <span class="muted small">Shown read-only in a browser.</span>
        <span class="spacer" />
        <button type="button" class="btn small" disabled={loading} onClick={() => load()}>
          {loading ? "Loading…" : "Refresh"}
        </button>
      </div>
      {err ? <p class="small atlas-warn-line">{err}</p> : null}
      {empty && !err ? <p class="muted small">{empty}</p> : null}
    </>
  );
}
