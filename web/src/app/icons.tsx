// The icons the page draws, on a 24-unit grid with one stroke width, in the caller's colour
// (currentColor). SVG elements only: no inline styles.

const GLYPHS = {
  atlas: "M12 2l3 7 7 3-7 3-3 7-3-7-7-3 7-3z",
  back: "M15 5l-7 7 7 7",
  bell: "M6 9a6 6 0 0 1 12 0c0 6 2.5 7 2.5 7h-17S6 15 6 9M10 20h4",
  changes: "M7 4v11M7 20.5a2.5 2.5 0 1 1 0-5 2.5 2.5 0 0 1 0 5M17 9a2.5 2.5 0 1 1 0-5 2.5 2.5 0 0 1 0 5M17 9c0 5-4 5-8 7",
  close: "M6 6l12 12M18 6L6 18",
  compose: "M4 20h16M5 16l1-4L16 3l4 4-10 9z",
  down: "M12 4v15M5 13l7 7 7-7",
  file: "M6 3h8l5 5v13H6zM14 3v5h5",
  folder: "M3 6h6l2 2h10v11H3z",
  jobs: "M12 3a9 9 0 1 1 0 18 9 9 0 0 1 0-18M12 7v5l4 2",
  keyboard: "M3 6h18v12H3zM7 10h.1M11 10h.1M15 10h.1M8 14h8",
  more: "M4 12a1 1 0 1 0 2 0 1 1 0 1 0-2 0M11 12a1 1 0 1 0 2 0 1 1 0 1 0-2 0M18 12a1 1 0 1 0 2 0 1 1 0 1 0-2 0",
  now: "M4 5h16v11h-9l-5 4v-4H4z",
  offline: "M10 7H7a5 5 0 0 0 0 10h3M14 7h3a5 5 0 0 1 0 10h-3M4 3l16 18",
  panel: "M3 5h18v14H3zM15 5v14",
  play: "M6 4l13 8-13 8z",
  plus: "M12 5v14M5 12h14",
  reload: "M20 5v5h-5M19.5 10A8 8 0 1 0 20 14",
  search: "M11 4a7 7 0 1 1 0 14 7 7 0 0 1 0-14M16 16l5 5",
  send: "M12 20V5M5 11l7-7 7 7",
  settings: "M4 7h9M17 7h3M4 17h3M11 17h9M15 4.5v5M9 14.5v5",
  sidebar: "M3 5h18v14H3zM9 5v14",
  spaces: "M4 4h7v7H4zM13 4h7v7h-7zM4 13h7v7H4zM13 13h7v7h-7z",
  stop: "M6 6h12v12H6z",
  tabs: "M3 8h18v12H3zM6 4h12",
  terminal: "M3 4h18v16H3zM7 9l3 3-3 3M13 15h4",
};
export type IconName = keyof typeof GLYPHS;

export function Icon({ name, size = 18, class: cls = "" }: { name: IconName; size?: number; class?: string }) {
  return (
    <svg class={`shrink-0 fill-none stroke-current ${cls}`} width={size} height={size} viewBox="0 0 24 24" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
      <path d={GLYPHS[name]} />
    </svg>
  );
}
