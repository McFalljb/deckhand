// How a number, a size, a time and a harness are written, once for all panels.

/** `1 folder`, `3 folders`, `2 kinds of change`. */
export const plural = (count, one, many = `${one}s`) => `${count} ${count === 1 ? one : many}`;

/** `950`, `12.3k`, `4.0M`. */
export const amount = (n = 0) => (n >= 1e6 ? `${(n / 1e6).toFixed(1)}M` : n >= 1000 ? `${(n / 1000).toFixed(1)}k` : String(n));

export const bytesText = (n = 0) => (n >= 1024 ? `${(n / 1024).toFixed(1)} KB` : `${n} B`);

/** How long ago, in the one unit that says it. */
export function ago(seconds, now = Date.now() / 1000) {
  if (!seconds) return "";
  const minutes = Math.floor(Math.max(0, now - seconds) / 60);
  if (minutes < 1) return "now";
  if (minutes < 60) return `${minutes}m`;
  if (minutes < 60 * 24) return `${Math.floor(minutes / 60)}h`;
  return `${Math.floor(minutes / 60 / 24)}d`;
}

export const HARNESS_ICONS = { pi: "pi", claude: "claude", codex: "codex", agy: "antigravity", antigravity: "antigravity", copilot: "copilot" };
export const harnessIcon = (id) => HARNESS_ICONS[id] ?? "terminal";
