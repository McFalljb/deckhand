// Paths as they are typed into a terminal or an agent's prompt, as `pane_drop_text`
// (src/core/files_drops.odin) has it.

/** For a POSIX shell: a `'` inside becomes `'\''`. */
export const shellQuote = (text) => `'${text.replaceAll("'", `'\\''`)}'`;

/**
 * Every path with a space after it; `""` when a name has a control character, which would be a key. An
 * agent's are from its folder `cwd`, and quoted only where a shell or its own commands could read them as
 * something else.
 * @param {string[]} paths @param {{ agent?: boolean, cwd?: string }} [into]
 */
export function pathsToType(paths, { agent = false, cwd = "" } = {}) {
  if (paths.some((path) => /[\x00-\x1f\x7f]/.test(path))) return "";
  const word = (path) => {
    const own = agent && cwd && path.startsWith(`${cwd}/`) ? path.slice(cwd.length + 1) : path;
    const safe = /^[-#]/.test(own) ? `./${own}` : own;
    return agent && /^[\w.+-][\w./+-]*$/.test(safe) ? safe : shellQuote(safe);
  };
  return paths.map((path) => `${word(path)} `).join("");
}
