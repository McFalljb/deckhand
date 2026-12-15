// The few icons the page draws itself (the confirmation bar, the This browser button, the phone
// terminal's Show keyboard, Compose and Send), from the native window's set (src/core/icons_core.odin, drawn in
// src/icons.odin): simple shapes on a 16-unit grid with one stroke width, in the caller's colour
// (currentColor). Everything else is the UI tree's. SVG elements only: no inline styles.

import type { ComponentChildren } from "preact";

// Shared with the tree renderer on its 24-unit grid.
export const GLYPHS = {
  anchor: "M15 5a3 3 0 1 1-6 0 3 3 0 1 1 6 0M12 8v13M7 11h10M3 14q1 6 9 7 8-1 9-7M2 17l1-3 3 1M18 15l3-1 1 3",
  atlas: "M12 2l3 7 7 3-7 3-3 7-3-7-7-3 7-3z",
  play: "M6 4l13 8-13 8z", pause: "M7 4v16M17 4v16", stop: "M5 5h14v14H5z",
  trash: "M3 6h18M9 3h6M6 6v15h12V6M10 10v7M14 10v7",
  mark_offline: "M10 7H7a5 5 0 0 0 0 10h3M14 7h3a5 5 0 0 1 0 10h-3M4 3l16 18",
};

// Monochrome Mark.svg. The visor is negative space, not a canvas-colour fill.
export function Skipper() {
  return <g transform="rotate(-6 16 16)" stroke="currentColor" stroke-linecap="round" fill="none">
    <path d="M4 9Q6 1 16 1T28 9Z" fill="currentColor" stroke="none" />
    <path d="M4.5 12.5h23" stroke-width="5" />
    <path d="M4.5 14v7a7.5 7.5 0 0 0 7.5 7.5h8a7.5 7.5 0 0 0 7.5-7.5v-7" stroke-width="3" />
    <path d="M12 18v4m8-4v4" stroke-width="3.5" />
  </g>;
}

export type IconName = keyof typeof GLYPHS | "skipper" | "alert" | "keyboard" | "browser" | "compose" | "send";

function paths(name: IconName): ComponentChildren {
  switch (name) {
    case "skipper": return <g transform="scale(.5)"><Skipper /></g>;
    case "alert":
      return <><path d="M8 2.75 14 13.25H2Z" /><path d="M8 6.5v3.25M8 11.4v.1" /></>;
    case "keyboard":
      return <><rect x="1.75" y="4" width="12.5" height="8" rx="1.25" /><path d="M4.5 6.5h.1M7 6.5h.1M9.5 6.5h.1M12 6.5h-.4M5 9.5h6" /></>;
    case "compose":
      return <><path d="M13 8.5V13a.5.5 0 0 1-.5.5h-9A.5.5 0 0 1 3 13V4a.5.5 0 0 1 .5-.5H8" /><path d="M7 9.5 7.4 7.6 12.6 2.4l1.5 1.5L8.9 9.1Z" /></>;
    case "send":
      return <path d="M8 13V3.5M4 7.25 8 3.25l4 4" />;
    case "browser":
      return <><rect x="1.5" y="2.5" width="13" height="11" rx="2" /><path d="M2 6h12M4 4.25h.1M6 4.25h.1" /></>;
  }
}

export function Icon({ name, size = 16, class: cls }: { name: IconName; size?: number; class?: string }) {
  return (
    <svg class={"icon " + (cls ?? "")} width={size} height={size} viewBox="0 0 16 16" aria-hidden="true">
      {Object.hasOwn(GLYPHS, name) ? <path transform="scale(.666667)" d={GLYPHS[name as keyof typeof GLYPHS]} /> : paths(name)}
    </svg>
  );
}
