// A manifest-only plugin on the Plugins page. The worker and pane examples are in tests/plugins/five.test.ts.
import { expect, test } from "bun:test";
import { changes, mod, NOTHING, open, press, read, REPO, seen, settle } from "./plugins";

test("Lazygit's commit pattern and the linked pane's Open in a shell click", async () => {
  const { id, name, panes, link_handlers, capabilities } = Bun.TOML.parse(read(`${REPO}examples/plugins/lazygit-pane/plugin.toml`));
  const [link] = link_handlers;
  const sha = "0a1b2c3d4e".repeat(5);
  const found = (text: string) => new RegExp(link.pattern).exec(text)?.[0];
  for (let digits = 1; digits <= 41; digits++) {
    const hash = sha.slice(0, digits);
    expect(found(`see ${hash}.`)).toBe(digits >= 7 && digits <= 40 ? hash : undefined);
  }
  for (const word of ["defacedly", "_123abcd", "123abcd_", "ABCDE123"]) expect(found(word)).toBeUndefined();
  expect(link.pattern).not.toMatch(/\(\?<?[=!]|\\[1-9k]/);
  expect(panes).toEqual([{ id: link.pane, kind: "terminal", title: "Lazygit", placement: "tab", argv: ["lazygit"] }]);
  const adds = { ...NOTHING, panes, link_handlers };
  await open({ plugins: seen(mod(id, name, { capabilities, adds })) });
  press(`launch-${link.pane}`);
  await settle();
  expect(changes()).toEqual([{ type: "shell.open", session: "ses_7" }, { type: "terminal.send_text", tab: "tab_41", text: "lazygit" }]);
});
