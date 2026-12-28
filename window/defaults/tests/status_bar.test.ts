// The status bar. (What draws them: sidebar.ts.)
import { beforeEach, describe, expect, test } from "bun:test";
import { begin, CORE, named, pills, setUi, show, StatusBar, texts } from "./sidebar";
beforeEach(begin);

// ---- the status bar ----

describe("the status bar", () => {
  beforeEach(() => void show(StatusBar));

  test("takes no space while connected and healthy", () => {
    setUi({ core: { state: "connected", detail: "v0.31.3" } });
    expect(named("Panel")).toEqual([]);
    expect(pills()).toEqual([]);
    expect(texts()).toEqual([]);
  });

  test("says how the core is while not connected", () => {
    expect(pills()).toEqual([["accent", "Connecting"]]);
    for (const [state, tone, word] of [
      ["reconnecting", "warning", "Reconnecting"],
      ["offline", "danger", "Disconnected"],
      ["disconnected", "danger", "Disconnected"],
      ["viewed_elsewhere", "info", "Viewed elsewhere"],
      ["snapshot", "neutral", "Snapshot"],
      ["new_one", "neutral", "New one"],
    ]) {
      setUi({ core: { state, detail: "why" } });
      expect(named("Panel").length).toBe(1);
      expect(named("Divider").length).toBe(1);
      expect(pills()).toEqual([[tone, word]]);
      expect(texts()).toContain("why");
    }
    expect(Object.keys(CORE)).toEqual(expect.arrayContaining(["connected", "reconnecting", "disconnected", "viewed_elsewhere"]));
  });
});
