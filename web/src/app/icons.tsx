// The few icons the page draws itself (the confirmation bar, the This browser button, the phone
// terminal's Show keyboard), from the native window's set (src/core/icons_core.odin, drawn in
// src/icons.odin): simple shapes on a 16-unit grid with one stroke width, in the caller's colour
// (currentColor). Everything else is the UI tree's. SVG elements only: no inline styles.

import type { ComponentChildren } from "preact";

export type IconName = "alert" | "keyboard" | "more";

function paths(name: IconName): ComponentChildren {
  switch (name) {
    case "alert":
      return <><path d="M8 2.75 14 13.25H2Z" /><path d="M8 6.5v3.25M8 11.4v.1" /></>;
    case "keyboard":
      return <><rect x="1.75" y="4" width="12.5" height="8" rx="1.25" /><path d="M4.5 6.5h.1M7 6.5h.1M9.5 6.5h.1M12 6.5h-.4M5 9.5h6" /></>;
    case "more":
      return <><circle cx="3.5" cy="8" r="1" class="fill" /><circle cx="8" cy="8" r="1" class="fill" /><circle cx="12.5" cy="8" r="1" class="fill" /></>;
  }
}

export function Icon({ name, size = 16, class: cls }: { name: IconName; size?: number; class?: string }) {
  return (
    <svg class={"icon " + (cls ?? "")} width={size} height={size} viewBox="0 0 16 16" aria-hidden="true">
      {paths(name)}
    </svg>
  );
}
